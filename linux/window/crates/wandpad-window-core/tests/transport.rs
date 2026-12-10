//! The production transport against a real user-scoped local socket.
//!
//! No GTK and no Host core are involved: a bare listener in the test process
//! speaks the same JSON lines the core writes, so a broken name, newline or
//! timeout rule fails here before the GTK binary exists.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::{fixture, kind_of};
use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Stream, prelude::*};
use wandpad_window_core::transport::{ReadOutcome, SocketTransport, Transport};

fn unique_name(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("wandpad-window-test-{tag}-{}-{nanos}", std::process::id())
}

fn read_line(reader: &mut BufReader<Stream>) -> String {
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .expect("read a line from the window");
    line.trim_end_matches(['\n', '\r']).to_owned()
}

fn write_line(reader: &mut BufReader<Stream>, line: &str) {
    let stream = reader.get_mut();
    stream.write_all(line.as_bytes()).expect("write");
    stream.write_all(b"\n").expect("write newline");
    stream.flush().expect("flush");
}

#[test]
fn the_socket_transport_round_trips_json_lines_with_a_real_listener() {
    let name = unique_name("roundtrip");
    let listener = ListenerOptions::new()
        .name(
            name.as_str()
                .to_ns_name::<GenericNamespaced>()
                .expect("valid test channel name"),
        )
        .create_sync()
        .expect("create a real user-scoped listener");

    let (results, reported) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let stream = listener.accept().expect("accept the window connection");
        let mut reader = BufReader::new(stream);

        let hello = read_line(&mut reader);
        if kind_of(&hello) != "hello" {
            let _ = results.send(Err(format!("expected hello, got {hello}")));
            return;
        }
        write_line(&mut reader, r#"{"proto":1,"kind":"hello_ok"}"#);

        let subscribe = read_line(&mut reader);
        if kind_of(&subscribe) != "subscribe" {
            let _ = results.send(Err(format!("expected subscribe, got {subscribe}")));
            return;
        }
        write_line(&mut reader, &fixture("snapshot.json"));
        let _ = results.send(Ok(()));
    });

    let mut transport = {
        // Exercise the production constructor and the test override the core
        // honours, then connect over the real user-scoped channel.
        // SAFETY: this integration-test binary is the only reader of the
        // variable, and it is set before constructing the transport.
        unsafe {
            std::env::set_var("WANDPAD_INSTANCE_NAME", &name);
        }
        let transport = SocketTransport::for_current_user();
        // SAFETY: as above; construction has read the value.
        unsafe {
            std::env::remove_var("WANDPAD_INSTANCE_NAME");
        }
        transport
    }
    .with_connect_timeout(Duration::from_secs(2))
    .with_read_timeout(Duration::from_millis(50));
    assert_eq!(transport.name(), name);
    transport.connect().expect("connect to the real listener");
    transport
        .write_line(r#"{"proto":1,"kind":"hello"}"#)
        .expect("write hello");

    let greeting = match transport.read_line().expect("read greeting") {
        ReadOutcome::Line(line) => line,
        other => panic!("expected the greeting, got {other:?}"),
    };
    assert_eq!(kind_of(&greeting), "hello_ok");

    transport
        .write_line(r#"{"proto":1,"kind":"subscribe"}"#)
        .expect("write subscribe");
    let snapshot = match transport.read_line().expect("read snapshot") {
        ReadOutcome::Line(line) => line,
        other => panic!("expected the snapshot, got {other:?}"),
    };
    assert_eq!(kind_of(&snapshot), "snapshot");
    let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot is JSON");
    assert_eq!(value["revision"], 7);
    assert_eq!(value["state"]["listener"]["port"], 17321);

    reported
        .recv_timeout(Duration::from_secs(5))
        .expect("the listener reports its result")
        .expect("the listener saw the expected lines");
    transport.close();
    server.join().expect("listener thread");
}

#[test]
fn reading_times_out_without_closing_the_channel() {
    let name = unique_name("idle");
    let listener = ListenerOptions::new()
        .name(
            name.as_str()
                .to_ns_name::<GenericNamespaced>()
                .expect("valid test channel name"),
        )
        .create_sync()
        .expect("create a real user-scoped listener");
    let (accepted, accepted_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let stream = listener.accept().expect("accept");
        accepted.send(()).unwrap();
        // Keep the connection open but silent until the client closes.
        let _stream = stream;
        std::thread::sleep(Duration::from_millis(400));
    });

    let mut transport = SocketTransport::new(name)
        .with_connect_timeout(Duration::from_secs(2))
        .with_read_timeout(Duration::from_millis(30));
    transport.connect().expect("connect");
    accepted_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("listener accepted");

    assert_eq!(
        transport.read_line().expect("an idle read"),
        ReadOutcome::Timeout
    );
    assert_eq!(
        transport.read_line().expect("a second idle read"),
        ReadOutcome::Timeout
    );

    transport.close();
    let _ = server.join();
}

#[test]
fn connecting_to_a_missing_channel_fails_quickly_instead_of_hanging() {
    let mut transport = SocketTransport::new(unique_name("missing"))
        .with_connect_timeout(Duration::from_millis(500));
    let started = Instant::now();
    assert!(transport.connect().is_err(), "a missing Host must fail");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a missing Host must not hang the window"
    );
    assert_eq!(
        transport.read_line().expect("a closed transport"),
        ReadOutcome::Closed
    );
}
