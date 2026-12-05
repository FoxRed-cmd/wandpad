//! Command-to-inject latency: a small rolling sample window and its
//! percentiles.
//!
//! One sample is the time between a Command entering the injection queue and
//! the platform backend call returning successfully for it. A refused
//! `input::apply` injected nothing and is not sampled. The numbers are logged
//! when a Session ends (see `crate::net`); nothing here is sent to the Client.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

/// How many samples are kept. At a few hundred Commands per second this is
/// roughly the last half minute of input; bounding it keeps the Host's memory
/// flat during long Sessions.
pub const WINDOW: usize = 4096;

/// A measured percentile set for one Session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencySnapshot {
    /// Number of Commands in the window.
    pub samples: usize,
    /// Nearest-rank median.
    pub p50: Duration,
    /// Nearest-rank 95th percentile.
    pub p95: Duration,
}

/// A rolling command-to-inject sample window.
#[derive(Debug)]
pub struct LatencyRecorder {
    samples: Mutex<VecDeque<u32>>,
}

impl Default for LatencyRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl LatencyRecorder {
    pub fn new() -> Self {
        Self {
            samples: Mutex::new(VecDeque::with_capacity(WINDOW)),
        }
    }

    /// Record one measurement, dropping the oldest sample once the window is
    /// full.
    pub fn record(&self, elapsed: Duration) {
        let micros = u32::try_from(elapsed.as_micros()).unwrap_or(u32::MAX);
        let mut samples = self.samples.lock().expect("latency sample lock");
        if samples.len() == WINDOW {
            samples.pop_front();
        }
        samples.push_back(micros);
    }

    /// The current window, or `None` when no Command has been measured.
    pub fn snapshot(&self) -> Option<LatencySnapshot> {
        let samples = self.samples.lock().expect("latency sample lock");
        percentiles(samples.iter().copied())
    }

    /// Forget every sample.
    pub fn clear(&self) {
        self.samples.lock().expect("latency sample lock").clear();
    }
}

/// Nearest-rank percentiles of a sample stream.
///
/// Sorts a copy, so the caller's order is irrelevant. `p50` of
/// `1..=100 ms` is exactly `50 ms` and `p95` is exactly `95 ms`; with an even
/// number of samples this deliberately does not average the two middle
/// values.
pub fn percentiles(samples: impl IntoIterator<Item = u32>) -> Option<LatencySnapshot> {
    let mut sorted: Vec<u32> = samples.into_iter().collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_unstable();
    Some(LatencySnapshot {
        samples: sorted.len(),
        p50: Duration::from_micros(nearest_rank(&sorted, 50)),
        p95: Duration::from_micros(nearest_rank(&sorted, 95)),
    })
}

/// The value at the nearest rank: `ceil(percent / 100 * n)`, 1-based.
fn nearest_rank(sorted: &[u32], percent: usize) -> u64 {
    let rank = (percent * sorted.len()).div_ceil(100).max(1);
    u64::from(sorted[rank - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn millis(values: impl IntoIterator<Item = u64>) -> Option<LatencySnapshot> {
        percentiles(
            values
                .into_iter()
                .map(|value| u32::try_from(value).unwrap() * 1_000),
        )
    }

    #[test]
    fn no_samples_has_no_percentiles() {
        assert_eq!(percentiles(std::iter::empty()), None);
    }

    #[test]
    fn one_sample_has_the_same_p50_and_p95() {
        let snapshot = millis([7]).expect("one sample");

        assert_eq!(snapshot.samples, 1);
        assert_eq!(snapshot.p50, Duration::from_millis(7));
        assert_eq!(snapshot.p95, Duration::from_millis(7));
    }

    #[test]
    fn one_hundred_ordered_samples_use_nearest_rank() {
        let snapshot = millis(1..=100).expect("samples");

        assert_eq!(snapshot.samples, 100);
        assert_eq!(snapshot.p50, Duration::from_millis(50));
        assert_eq!(snapshot.p95, Duration::from_millis(95));
    }

    #[test]
    fn order_does_not_matter() {
        let ascending = millis([1, 2, 3, 4, 5]);
        let shuffled = millis([4, 1, 5, 2, 3]);

        assert_eq!(ascending, shuffled);
        // ceil(0.50 * 5) = 3 and ceil(0.95 * 5) = 5.
        assert_eq!(ascending.expect("samples").p50, Duration::from_millis(3));
        assert_eq!(ascending.expect("samples").p95, Duration::from_millis(5));
    }

    #[test]
    fn tiny_windows_round_up_to_the_last_sample() {
        let snapshot = millis([2, 9]).expect("samples");

        assert_eq!(snapshot.p50, Duration::from_millis(2));
        assert_eq!(snapshot.p95, Duration::from_millis(9));
    }

    #[test]
    fn the_recorder_keeps_only_the_most_recent_window() {
        let recorder = LatencyRecorder::new();
        for micros in 0..(WINDOW as u32 + 10) {
            recorder.record(Duration::from_micros(u64::from(micros)));
        }

        let snapshot = recorder.snapshot().expect("samples");
        assert_eq!(snapshot.samples, WINDOW);
        assert_eq!(snapshot.p50, Duration::from_micros(2_057));
        assert_eq!(snapshot.p95, Duration::from_micros(3_901));
    }

    #[test]
    fn clear_empties_the_window() {
        let recorder = LatencyRecorder::new();
        recorder.record(Duration::from_millis(1));
        recorder.clear();

        assert_eq!(recorder.snapshot(), None);
    }
}
