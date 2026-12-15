//! `horarium mcp` as a client launches it: a child process on pipes.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use horarium_collector_api::{Catalog, CoalescerConfig, Exclusions, ReplayCollector};
use horarium_commands::Recorder;
use serde_json::{Value, json};
use tempfile::TempDir;

fn database(directory: &TempDir) -> PathBuf {
    let path = directory.path().join("horarium.db");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stream = ReplayCollector::open(root.join("../../fixtures/replay/office-day.jsonl"))
        .expect("fixture");
    let mut recorder = Recorder::open(
        &path,
        CoalescerConfig::default(),
        Catalog::default(),
        Exclusions::built_in(),
    )
    .expect("open");
    for input in stream.inputs() {
        recorder.record(input.clone()).expect("record");
    }
    recorder.finish().expect("finish");
    path
}

fn send(stdin: &mut impl std::io::Write, message: &Value) {
    writeln!(stdin, "{message}").expect("write");
    stdin.flush().expect("flush");
}

fn receive(stdout: &mut impl BufRead, id: u64) -> Value {
    loop {
        let mut line = String::new();
        assert!(
            stdout.read_line(&mut line).expect("read") > 0,
            "the server closed the output"
        );
        // Everything on the standard output is a JSON-RPC message.
        let message: Value = serde_json::from_str(&line)
            .unwrap_or_else(|error| panic!("not JSON: {line:?}: {error}"));
        assert_eq!(message["jsonrpc"], "2.0", "{line}");
        if message["id"] == id {
            return message;
        }
    }
}

use std::io::BufRead;

#[test]
fn the_server_speaks_on_the_standard_streams_and_has_no_socket() {
    let directory = TempDir::new().expect("directory");
    let database = database(&directory);
    let mut child = Command::new(env!("CARGO_BIN_EXE_horarium"))
        .arg("--database")
        .arg(&database)
        .arg("mcp")
        .env("HOME", directory.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    send(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "raw-client", "version": "0"},
        }}),
    );
    let init = receive(&mut stdout, 1);
    assert_eq!(init["result"]["serverInfo"]["name"], "horarium");
    send(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );
    send(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "stats_total", "arguments": {"from": "2027-03-01"},
        }}),
    );
    let reply = receive(&mut stdout, 2);
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    let body: Value = serde_json::from_str(text).expect("JSON result");
    assert_eq!(body["total_seconds"], 1260);

    // No open socket, listening or not.
    #[cfg(target_os = "linux")]
    for entry in std::fs::read_dir(format!("/proc/{}/fd", child.id())).expect("fds") {
        let target = std::fs::read_link(entry.expect("fd").path()).expect("link");
        assert!(
            !target.to_string_lossy().starts_with("socket:"),
            "the server holds {}",
            target.display()
        );
    }

    // Closing the input ends the server.
    drop(stdin);
    let status = child.wait().expect("wait");
    assert!(status.success(), "{status}");
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut stdout, &mut rest).expect("rest");
    assert_eq!(rest, "");
}

#[test]
fn mcp_takes_no_other_arguments() {
    for args in [&["mcp", "--json"][..], &["mcp", "today"][..]] {
        let status = Command::new(env!("CARGO_BIN_EXE_horarium"))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run");
        assert_eq!(status.code(), Some(2), "{args:?}");
    }
}
