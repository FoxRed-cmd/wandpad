//! Wire scroll direction to platform wheel units.
//!
//! Kept free of any display or OS handle so both mappings can be unit-tested
//! on every CI platform. The protocol direction is positive `dy` following the
//! finger down and positive `dx` following it right; each backend flips only
//! the signs its platform expects.

/// One wheel notch in Windows' `mouseData` units.
#[cfg(any(windows, test))]
pub(crate) const WHEEL_DELTA: i32 = 120;

/// X11 wheel buttons, one press/release pair per notch.
#[cfg(any(target_os = "linux", test))]
const X11_WHEEL_UP: u8 = 4;
#[cfg(any(target_os = "linux", test))]
const X11_WHEEL_DOWN: u8 = 5;
#[cfg(any(target_os = "linux", test))]
const X11_WHEEL_LEFT: u8 = 6;
#[cfg(any(target_os = "linux", test))]
const X11_WHEEL_RIGHT: u8 = 7;

/// One X11 wheel action: a button and a positive press count.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct X11Wheel {
    pub button: u8,
    pub notches: i32,
}

/// Translate protocol scroll notches into X11 wheel button presses.
///
/// Positive `dy` follows the finger down, so it maps to wheel-down (button 5);
/// positive `dx` follows it right, so it maps to wheel-right (button 7).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn x11_scroll(vertical: i32, horizontal: i32) -> Vec<X11Wheel> {
    let mut events = Vec::new();
    match vertical.signum() {
        1 => events.push(X11Wheel {
            button: X11_WHEEL_DOWN,
            notches: vertical,
        }),
        -1 => events.push(X11Wheel {
            button: X11_WHEEL_UP,
            notches: -vertical,
        }),
        _ => {}
    }
    match horizontal.signum() {
        1 => events.push(X11Wheel {
            button: X11_WHEEL_RIGHT,
            notches: horizontal,
        }),
        -1 => events.push(X11Wheel {
            button: X11_WHEEL_LEFT,
            notches: -horizontal,
        }),
        _ => {}
    }
    events
}

/// One Windows wheel action: a `mouseData` delta and whether it is horizontal.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowsWheel {
    pub horizontal: bool,
    pub delta: i32,
}

/// Translate protocol scroll notches into Windows wheel deltas.
///
/// Windows reports wheel-up and wheel-right as positive, so the vertical sign
/// flips and the horizontal one does not. Zero axes are omitted.
#[cfg(any(windows, test))]
pub(crate) fn windows_scroll(vertical: i32, horizontal: i32) -> Vec<WindowsWheel> {
    let mut events = Vec::new();
    if vertical != 0 {
        events.push(WindowsWheel {
            horizontal: false,
            delta: -vertical * WHEEL_DELTA,
        });
    }
    if horizontal != 0 {
        events.push(WindowsWheel {
            horizontal: true,
            delta: horizontal * WHEEL_DELTA,
        });
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x11_positive_vertical_is_wheel_down() {
        assert_eq!(
            x11_scroll(2, 0),
            vec![X11Wheel {
                button: X11_WHEEL_DOWN,
                notches: 2
            }]
        );
    }

    #[test]
    fn x11_negative_vertical_is_wheel_up() {
        assert_eq!(
            x11_scroll(-3, 0),
            vec![X11Wheel {
                button: X11_WHEEL_UP,
                notches: 3
            }]
        );
    }

    #[test]
    fn x11_horizontal_keeps_the_protocol_direction() {
        assert_eq!(
            x11_scroll(0, 1),
            vec![X11Wheel {
                button: X11_WHEEL_RIGHT,
                notches: 1
            }]
        );
        assert_eq!(
            x11_scroll(0, -4),
            vec![X11Wheel {
                button: X11_WHEEL_LEFT,
                notches: 4
            }]
        );
    }

    #[test]
    fn x11_reports_both_axes_and_omits_zero_axes() {
        assert_eq!(x11_scroll(0, 0), vec![]);
        assert_eq!(
            x11_scroll(1, -2),
            vec![
                X11Wheel {
                    button: X11_WHEEL_DOWN,
                    notches: 1
                },
                X11Wheel {
                    button: X11_WHEEL_LEFT,
                    notches: 2
                },
            ]
        );
    }

    #[test]
    fn windows_positive_vertical_is_a_negative_wheel_delta() {
        assert_eq!(
            windows_scroll(2, 0),
            vec![WindowsWheel {
                horizontal: false,
                delta: -2 * WHEEL_DELTA
            }]
        );
    }

    #[test]
    fn windows_negative_vertical_is_a_positive_wheel_delta() {
        assert_eq!(
            windows_scroll(-3, 0),
            vec![WindowsWheel {
                horizontal: false,
                delta: 3 * WHEEL_DELTA
            }]
        );
    }

    #[test]
    fn windows_horizontal_keeps_the_protocol_sign() {
        assert_eq!(
            windows_scroll(0, 1),
            vec![WindowsWheel {
                horizontal: true,
                delta: WHEEL_DELTA
            }]
        );
        assert_eq!(
            windows_scroll(0, -4),
            vec![WindowsWheel {
                horizontal: true,
                delta: -4 * WHEEL_DELTA
            }]
        );
    }

    #[test]
    fn windows_reports_both_axes_and_omits_zero_axes() {
        assert_eq!(windows_scroll(0, 0), vec![]);
        assert_eq!(
            windows_scroll(-1, 2),
            vec![
                WindowsWheel {
                    horizontal: false,
                    delta: WHEEL_DELTA
                },
                WindowsWheel {
                    horizontal: true,
                    delta: 2 * WHEEL_DELTA
                },
            ]
        );
    }
}
