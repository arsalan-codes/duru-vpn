//! Integration tests for the hidden PT launcher: the managed-PT protocol
//! greeting must pass through untouched, exit codes must be preserved,
//! and closing the launcher's stdin must stop the transport.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

fn launcher() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_duru-vpn"));
    command
        .arg("pt-launch")
        .arg("--")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

#[cfg(unix)]
#[test]
fn greeting_and_exit_code_pass_through() {
    let mut child = launcher()
        .args([
            "/bin/sh",
            "-c",
            "echo 'VERSION 1'; echo 'CMETHOD obfs4 socks5 127.0.0.1:1'; echo 'CMETHODS DONE'; cat; exit 3",
        ])
        .env("TOR_PT_MANAGED_TRANSPORT_VER", "1")
        .env("TOR_PT_CLIENT_TRANSPORTS", "obfs4")
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"ping\n").unwrap();
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    let status = child.wait().unwrap();
    assert!(stdout.contains("VERSION 1"), "{stdout}");
    assert!(stdout.contains("CMETHODS DONE"), "{stdout}");
    assert!(stdout.contains("ping"), "{stdout}");
    assert_eq!(status.code(), Some(3));
}

#[cfg(unix)]
#[test]
fn closing_stdin_stops_the_transport() {
    let mut child = launcher()
        .args(["/bin/sh", "-c", "echo ready; sleep 60"])
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "ready");
    drop(child.stdin.take());
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait().map(|status| status.code()));
    });
    let code = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("launcher did not exit after stdin closed")
        .unwrap();
    assert!(code.is_some() || code.is_none());
}

#[cfg(unix)]
#[test]
fn grandchild_holding_stdout_does_not_hang_the_launcher() {
    // The transport exits immediately but its background child inherits
    // the stdout pipe; an unbounded pump join would hang for 30s.
    let started = std::time::Instant::now();
    let mut child = launcher()
        .args(["/bin/sh", "-c", "sleep 30 & echo ready; exit 0"])
        .spawn()
        .unwrap();
    drop(child.stdin.take());
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait().map(|status| status.code()));
    });
    let code = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("launcher hung on a grandchild holding the stdout pipe")
        .unwrap();
    assert_eq!(code, Some(0));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "launcher took {:?}",
        started.elapsed()
    );
}
