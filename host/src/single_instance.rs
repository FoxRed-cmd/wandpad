//! Single instance and the tiny command channel shared with `wandpad status`.
//!
//! The Host owns one local socket name. A second `wandpad` launches, connects
//! to that name and asks the running Host to show its window; it never binds a
//! second WebSocket listener. `wandpad status` uses the same channel, so it
//! works without any HTTP or web surface.
//!
//! Interprocess is used because it wraps the native primitive — an abstract
//! Unix socket on Linux and a named pipe on Windows — behind one API and
//! handles the name-reclamation details. Dependencies are permissive
//! (`0BSD OR Apache-2.0`).

use std::io::{self, BufRead, BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use interprocess::local_socket::{
    GenericNamespaced, ListenerNonblockingMode, ListenerOptions, Stream, prelude::*,
};

use crate::status::StatusHandle;

/// The local socket name shared by every launch of the Host.
pub const SOCKET_NAME: &str = "wandpad-host-v1";

/// Requests understood by the running Host.
pub const REQUEST_SHOW: &str = "show";
/// Asks for the one-line Host state.
pub const REQUEST_STATUS: &str = "status";

/// What the IPC thread tells the window to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// Unhide and focus the window.
    Show,
}

/// Wakes the egui window after a control message has been queued.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The listening side of the single-instance channel.
pub struct IpcServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl IpcServer {
    /// Bind the single-instance name and serve requests until dropped.
    ///
    /// Binding happens on the calling thread, so a second Host fails here
    /// before it can start a listener.
    pub fn start(
        name: &str,
        status: StatusHandle,
        control: Sender<Control>,
        wake: Wake,
    ) -> io::Result<Self> {
        let socket_name = name.to_ns_name::<GenericNamespaced>()?;
        let listener = ListenerOptions::new()
            .name(socket_name)
            .nonblocking(ListenerNonblockingMode::Accept)
            .create_sync()?;

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("wandpad-ipc".to_owned())
            .spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok(mut stream) => handle_request(&mut stream, &status, &control, &wake),
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(50)),
                    }
                }
            })?;

        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn handle_request(
    stream: &mut Stream,
    status: &StatusHandle,
    control: &Sender<Control>,
    wake: &Wake,
) {
    let mut line = String::new();
    {
        let mut reader = BufReader::new(&mut *stream);
        if reader.read_line(&mut line).is_err() {
            return;
        }
    }

    let response = match line.trim() {
        REQUEST_SHOW => {
            let _ = control.send(Control::Show);
            wake();
            "ok".to_owned()
        }
        REQUEST_STATUS => status.summary(),
        other => format!("unknown request: {other}"),
    };

    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(b"\n");
    let _ = stream.flush();
}

/// Send one request to a running Host.
///
/// An error means no Host is listening on the name (or the channel failed).
pub fn request(name: &str, message: &str) -> io::Result<String> {
    let socket_name = name.to_ns_name::<GenericNamespaced>()?;
    let mut stream = Stream::connect(socket_name)?;
    stream.write_all(message.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;

    let mut response = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut response)?;
    Ok(response.trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    static NEXT_NAME: AtomicU64 = AtomicU64::new(0);

    fn unique_name() -> String {
        format!(
            "wandpad-test-{}-{}",
            std::process::id(),
            NEXT_NAME.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn start(
        name: &str,
    ) -> (
        IpcServer,
        StatusHandle,
        std::sync::mpsc::Receiver<Control>,
        Arc<AtomicUsize>,
    ) {
        let status = StatusHandle::new(17321, false);
        status.set_listening(17321);
        let (control, requests) = std::sync::mpsc::channel();
        let wakes = Arc::new(AtomicUsize::new(0));
        let wake_counter = Arc::clone(&wakes);
        let wake: Wake = Arc::new(move || {
            wake_counter.fetch_add(1, Ordering::SeqCst);
        });
        let server = IpcServer::start(name, status.clone(), control, wake)
            .expect("start the single-instance server");
        (server, status, requests, wakes)
    }

    #[test]
    fn status_returns_the_shared_state_without_a_web_server() {
        let name = unique_name();
        let (server, status, _requests, _wakes) = start(&name);
        status.session_started();

        let response = request(&name, REQUEST_STATUS).expect("ask the running Host");

        assert_eq!(
            response,
            "running on port 17321; 1 active Session; full text unavailable"
        );
        drop(server);
    }

    #[test]
    fn show_wakes_the_window_and_is_acknowledged() {
        let name = unique_name();
        let (server, _status, requests, wakes) = start(&name);

        let response = request(&name, REQUEST_SHOW).expect("ask the running Host");
        assert_eq!(response, "ok");
        assert_eq!(
            requests
                .recv_timeout(Duration::from_secs(2))
                .expect("a show request arrives"),
            Control::Show
        );
        assert_eq!(wakes.load(Ordering::SeqCst), 1);

        drop(server);
    }

    #[test]
    fn a_second_listener_for_the_same_name_is_rejected() {
        let name = unique_name();
        let (server, _status, _requests, _wakes) = start(&name);

        let second = IpcServer::start(
            &name,
            StatusHandle::new(17321, false),
            std::sync::mpsc::channel().0,
            Arc::new(|| {}),
        );

        assert!(second.is_err(), "only one Host may own the name");
        drop(server);
    }

    #[test]
    fn a_request_without_a_running_host_fails() {
        let name = unique_name();

        assert!(request(&name, REQUEST_STATUS).is_err());
    }

    #[test]
    fn an_unknown_request_gets_a_readable_answer() {
        let name = unique_name();
        let (server, _status, requests, wakes) = start(&name);

        let response = request(&name, "nonsense").expect("ask the running Host");

        assert_eq!(response, "unknown request: nonsense");
        assert_eq!(wakes.load(Ordering::SeqCst), 0);
        assert!(requests.try_recv().is_err());
        drop(server);
    }

    #[test]
    fn requests_are_serialized_across_threads() {
        let name = unique_name();
        let (server, status, _requests, _wakes) = start(&name);
        status.session_started();
        let expected = status.summary();
        let seen = Arc::new(Mutex::new(Vec::new()));

        let threads: Vec<_> = (0..4)
            .map(|_| {
                let name = name.clone();
                let seen = Arc::clone(&seen);
                thread::spawn(move || {
                    let response = request(&name, REQUEST_STATUS).expect("status works");
                    seen.lock().expect("seen lock").push(response);
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("status thread finishes");
        }

        let seen = seen.lock().expect("seen lock");
        assert_eq!(seen.len(), 4);
        assert!(seen.iter().all(|response| *response == expected));
        drop(server);
    }
}
