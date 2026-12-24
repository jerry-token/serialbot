// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! End-to-end tests: a real MCP client talks to the server over HTTP, and
//! the sessions run on mock devices.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test harness helpers outside #[test] functions"
)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::service::{RoleClient, RunningService};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use serde_json::{Value, json};
use serialbot_core::names::NameBook;
use serialbot_core::transport::mock::{self, MockDevice};
use serialbot_core::transport::serial::{PortInfo, PortKind};
use serialbot_core::transport::{Connection, TransportError};
use serialbot_core::{SessionManager, SessionOptions, SystemClock};
use serialbot_mcp::guard::{Action, AllowAll, Approval, Guard};
use serialbot_mcp::{McpOptions, SerialTools, router, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

/// An FTDI adapter on `path` reporting `serial`.
fn ftdi(path: &str, serial: &str) -> PortInfo {
    PortInfo {
        path: path.into(),
        kind: PortKind::Usb {
            vid: 0x0403,
            pid: 0x6001,
            serial_number: Some(serial.into()),
            manufacturer: None,
            product: None,
        },
    }
}

const TOKEN: &str = "test-token-0123456789";

type Devices = Arc<Mutex<HashMap<String, MockDevice>>>;

struct Harness {
    addr: SocketAddr,
    devices: Devices,
    manager: Arc<SessionManager>,
    shutdown: CancellationToken,
    /// What `port.list` finds; tests may plug ports in and out.
    ports: Arc<Mutex<Vec<PortInfo>>>,
}

impl Harness {
    /// Starts a server whose ports named `mock*` open as mock devices.
    async fn start() -> Self {
        Self::start_with(Arc::new(AllowAll)).await
    }

    /// Like [`Harness::start`], asking `guard` before every action.
    async fn start_with(guard: Arc<dyn Guard>) -> Self {
        Self::start_full(guard, None).await
    }

    /// Like [`Harness::start_with`], with protocol files in `protocols`.
    async fn start_full(guard: Arc<dyn Guard>, protocols: Option<std::path::PathBuf>) -> Self {
        let devices: Devices = Arc::default();
        let registry = Arc::clone(&devices);
        let opener = move |config: &serialbot_core::transport::serial::SerialConfig| -> Result<Connection, TransportError> {
            if !config.path.starts_with("mock") {
                return Err(TransportError::NotFound(config.path.clone()));
            }
            let (connection, device) = mock::connection(&config.path, Duration::from_millis(5));
            registry.lock().unwrap().insert(config.path.clone(), device);
            Ok(connection)
        };
        let manager = Arc::new(SessionManager::new(
            Box::new(opener),
            Arc::new(SystemClock),
            SessionOptions::default(),
        ));
        let ports = Arc::new(Mutex::new(vec![
            PortInfo {
                path: "mock0".into(),
                kind: PortKind::Usb {
                    vid: 0x1a86,
                    pid: 0x7523,
                    serial_number: None,
                    manufacturer: Some("wch.cn".into()),
                    product: Some("USB Serial".into()),
                },
            },
            PortInfo {
                path: "mock1".into(),
                kind: PortKind::Unknown,
            },
            ftdi("mock2", "A1"),
        ]));
        let present = Arc::clone(&ports);
        let lister = move || Ok(present.lock().unwrap().clone());
        let mut tools = SerialTools::new(Arc::clone(&manager), Arc::new(lister))
            .with_guard(guard)
            .with_names(Arc::new(NameBook::default()));
        if let Some(dir) = protocols {
            tools = tools.with_protocols_dir(dir);
        }
        let shutdown = CancellationToken::new();
        let options = McpOptions::new(TOKEN).unwrap();
        let app = router(tools, &options, &shutdown);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, app, shutdown.clone()));
        Self {
            addr,
            devices,
            manager,
            shutdown,
            ports,
        }
    }

    fn url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    async fn client(&self) -> RunningService<RoleClient, ClientConfig> {
        let transport = StreamableHttpClientTransport::from_config(
            StreamableHttpClientTransportConfig::with_uri(self.url()).auth_header(TOKEN),
        );
        ClientConfig::default().serve(transport).await.unwrap()
    }

    fn device(&self, port: &str) -> MockDevice {
        self.devices.lock().unwrap()[port].clone()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.manager.close_all();
    }
}

async fn call(
    client: &RunningService<RoleClient, ClientConfig>,
    tool: &'static str,
    args: Value,
) -> CallToolResult {
    let Value::Object(args) = args else {
        panic!("arguments must be an object");
    };
    client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args))
        .await
        .unwrap()
}

/// Calls a tool that must succeed and returns its structured result.
async fn ok(
    client: &RunningService<RoleClient, ClientConfig>,
    tool: &'static str,
    args: Value,
) -> Value {
    let result = call(client, tool, args).await;
    assert_ne!(result.is_error, Some(true), "{tool} failed: {result:?}");
    result.structured_content.expect("structured result")
}

/// Calls a tool that must fail and returns its error text.
async fn err(
    client: &RunningService<RoleClient, ClientConfig>,
    tool: &'static str,
    args: Value,
) -> String {
    let result = call(client, tool, args).await;
    assert_eq!(result.is_error, Some(true), "{tool} succeeded: {result:?}");
    result.content[0]
        .as_text()
        .expect("text error")
        .text
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_the_curated_tools_with_annotations() {
    let h = Harness::start().await;
    let client = h.client().await;
    let tools = client.list_all_tools().await.unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "command.call",
            "command.list",
            "io.read",
            "io.send_and_expect",
            "io.signals",
            "io.wait_for",
            "io.write",
            "log.mark",
            "log.query",
            "port.list",
            "session.close",
            "session.configure",
            "session.list",
            "session.open",
            "session.release",
            "session.reopen",
        ]
    );
    let hints: HashMap<&str, (Option<bool>, Option<bool>)> = tools
        .iter()
        .map(|t| {
            let a = t.annotations.as_ref().expect("annotations");
            (t.name.as_ref(), (a.read_only_hint, a.destructive_hint))
        })
        .collect();
    assert_eq!(hints["io.read"].0, Some(true));
    assert_eq!(hints["io.wait_for"].0, Some(true));
    assert_eq!(hints["io.write"], (Some(false), Some(true)));
    assert_eq!(hints["session.open"], (Some(false), Some(false)));
    for tool in &tools {
        assert!(
            tool.output_schema.is_some(),
            "{} has an output schema",
            tool.name
        );
    }
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_are_released_reopened_and_configured() {
    let h = Harness::start().await;
    let client = h.client().await;
    ok(
        &client,
        "session.open",
        json!({"port": "mock0", "alias": "board"}),
    )
    .await;

    let released = ok(&client, "session.release", json!({"session": "board"})).await;
    assert_eq!(released["state"], "closed");
    assert!(
        err(
            &client,
            "io.write",
            json!({"session": "board", "text": "x"})
        )
        .await
        .contains("Disconnected")
    );
    // The port is free: a new session could take it (the mock reopens it).
    let reopened = ok(
        &client,
        "session.reopen",
        json!({"session": "board", "wait_ms": 1000}),
    )
    .await;
    assert_eq!(reopened["state"], "open");
    ok(
        &client,
        "io.write",
        json!({"session": "board", "text": "hi"}),
    )
    .await;
    assert_eq!(h.device("mock0").take_written(), b"hi");
    assert!(
        err(
            &client,
            "session.reopen",
            json!({"session": "board", "wait_ms": 60_001})
        )
        .await
        .contains("at most")
    );
    // Reopening an open session does nothing.
    ok(&client, "session.reopen", json!({"session": "board"})).await;

    let configured = ok(
        &client,
        "session.configure",
        json!({"session": "board", "baud_rate": 921_600}),
    )
    .await;
    assert_eq!(configured["state"], "open");
    assert_eq!(h.device("mock0").baud_rate(), 921_600);
    assert!(
        err(
            &client,
            "session.configure",
            json!({"session": "board", "baud_rate": 0})
        )
        .await
        .contains("positive")
    );

    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_decode_messages_with_built_in_and_user_protocols() {
    let dir = std::env::temp_dir().join(format!("serialbot-mcp-protocols-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("line.toml"),
        "name = \"Line\"\n[frame]\nend = \"0A\"\n[[field]]\nname = \"text\"\ntype = \"ascii\"\n",
    )
    .unwrap();
    let h = Harness::start_full(Arc::new(AllowAll), Some(dir.clone())).await;
    let client = h.client().await;
    ok(
        &client,
        "session.open",
        json!({"port": "mock0", "alias": "plc"}),
    )
    .await;
    // The request is built from field values; the CRC is worked out.
    let request = json!({"session": "plc", "frame": {
        "protocol": "template:modbus-requests",
        "values": {"slave": "1", "function": "Read holding registers", "register": "0", "count or value": "2"},
    }});
    let written = ok(&client, "io.write", request).await;
    assert_eq!(written["bytes"], 8);
    assert_eq!(
        h.device("mock0").take_written(),
        [0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B]
    );
    let bad = json!({"session": "plc", "frame": {"protocol": "template:modbus-requests", "values": {"slave": "300"}}});
    let e = err(&client, "io.write", bad).await;
    assert!(e.contains("slave"), "{e}");
    let both = json!({"session": "plc", "hex": "01", "frame": {"protocol": "user:line"}});
    assert!(
        err(&client, "io.write", both)
            .await
            .contains("not more than one")
    );
    let unknown = json!({"session": "plc", "frame": {"protocol": "modbus-rtu"}});
    let e = err(&client, "io.write", unknown).await;
    assert!(e.contains("user:line, template:example"), "{e}");
    h.device("mock0")
        .send(&[0x01, 0x03, 0x04, 0x00, 0xE7, 0x01, 0xA2, 0xCA, 0x2D]);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let read = loop {
        let read = ok(
            &client,
            "io.read",
            json!({"session": "plc", "decode": "modbus-rtu"}),
        )
        .await;
        if read["frames"].as_array().is_some_and(|f| f.len() == 2) {
            break read;
        }
        assert!(std::time::Instant::now() < deadline, "{read}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(read["entries"], json!([]));
    let frames = &read["frames"];
    assert_eq!(frames[0]["direction"], "tx");
    assert_eq!(frames[0]["name"], "Read Holding Registers (03)");
    assert_eq!(frames[1]["summary"], "slave 1 · 0=231 1=418");
    assert_eq!(frames[1]["status"], "ok");
    assert_eq!(frames[1]["fields"][3]["name"], "register 0");
    assert_eq!(frames[1]["fields"][3]["value"], 231);
    assert_eq!(frames[1]["bytes"], "01 03 04 00 E7 01 A2 CA 2D");

    // The user's protocol files, and a read without decode keeps entries.
    let read = ok(
        &client,
        "io.read",
        json!({"session": "plc", "decode": "user:line"}),
    )
    .await;
    assert_eq!(read["frames"][0]["name"], "Line");
    let plain = ok(&client, "io.read", json!({"session": "plc"})).await;
    assert!(plain.get("frames").is_none());
    assert!(!plain["entries"].as_array().unwrap().is_empty());
    let e = err(
        &client,
        "io.read",
        json!({"session": "plc", "decode": "mavlink"}),
    )
    .await;
    assert!(e.contains("modbus-rtu, slcan, user:line"), "{e}");
    // Frames are built from the user's protocol files too.
    let line =
        json!({"session": "plc", "frame": {"protocol": "user:line", "values": {"text": "hi"}}});
    ok(&client, "io.write", line).await;
    assert_eq!(h.device("mock0").take_written(), b"hi\n");
    client.cancel().await.unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_keeps_the_session_and_open_continues_it() {
    let h = Harness::start().await;
    let client = h.client().await;
    ok(
        &client,
        "session.open",
        json!({"port": "mock0", "alias": "board"}),
    )
    .await;
    // Closing keeps the session and its log, so the user can look back at
    // what the agent did.
    let closed = ok(&client, "session.close", json!({"session": "board"})).await;
    assert_eq!(closed["state"], "closed");
    let listed = ok(&client, "session.list", json!({})).await;
    assert_eq!(listed["sessions"][0]["state"], "closed");
    let read = ok(&client, "io.read", json!({"session": "board"})).await;
    assert!(
        read["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["data"] == "released")
    );
    assert!(
        err(
            &client,
            "io.write",
            json!({"session": "board", "text": "x"})
        )
        .await
        .contains("Disconnected")
    );
    // Closing twice is fine; session.reopen continues it.
    ok(&client, "session.close", json!({"session": "board"})).await;
    let reopened = ok(&client, "session.reopen", json!({"session": "board"})).await;
    assert_eq!(reopened["state"], "open");

    // session.open on the same port continues the closed session too, with
    // the new settings and a new alias if one is given.
    ok(&client, "session.close", json!({"session": "board"})).await;
    let again = ok(
        &client,
        "session.open",
        json!({"port": "mock0", "baud_rate": 9600, "alias": "dut"}),
    )
    .await;
    assert_eq!(again["id"], "s1");
    assert_eq!(again["alias"], "dut");
    assert_eq!(again["state"], "open");
    let listed = ok(&client, "session.list", json!({})).await;
    assert_eq!(listed["sessions"].as_array().unwrap().len(), 1);
    ok(&client, "io.write", json!({"session": "dut", "text": "ok"})).await;
    assert_eq!(h.device("mock0").take_written(), b"ok");
    // Without an alias the old one stays.
    ok(&client, "session.close", json!({"session": "dut"})).await;
    let kept = ok(&client, "session.open", json!({"port": "mock0"})).await;
    assert_eq!(
        (kept["id"].clone(), kept["alias"].clone()),
        (json!("s1"), json!("dut"))
    );
    // An alias taken by another session is refused and the session stays closed.
    ok(
        &client,
        "session.open",
        json!({"port": "mock1", "alias": "other"}),
    )
    .await;
    ok(&client, "session.close", json!({"session": "dut"})).await;
    assert!(
        err(
            &client,
            "session.open",
            json!({"port": "mock0", "alias": "other"})
        )
        .await
        .contains("other")
    );
    let listed = ok(&client, "session.list", json!({})).await;
    assert_eq!(listed["sessions"][0]["state"], "closed");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn markers_and_queries_summarize_the_log() {
    let h = Harness::start().await;
    let client = h.client().await;
    ok(&client, "session.open", json!({"port": "mock0"})).await;
    let device = h.device("mock0");
    device.send(b"boot\r\n");
    ok(
        &client,
        "io.wait_for",
        json!({"session": "s1", "pattern": "boot", "cursor": 0}),
    )
    .await;
    let mark = ok(
        &client,
        "log.mark",
        json!({"session": "s1", "label": "reset 1"}),
    )
    .await;
    assert_eq!(mark["cursor"], mark["seq"].as_u64().unwrap() + 1);
    ok(
        &client,
        "io.write",
        json!({"session": "s1", "text": "AT\r\n"}),
    )
    .await;
    device.send(b"ERR 5\r\n");
    ok(
        &client,
        "io.wait_for",
        json!({"session": "s1", "pattern": "ERR", "cursor": 0}),
    )
    .await;
    device.send(b"ready\r\n");
    ok(
        &client,
        "io.wait_for",
        json!({"session": "s1", "pattern": "ready", "cursor": 0}),
    )
    .await;

    let q = ok(
        &client,
        "log.query",
        json!({"session": "s1", "after_marker": "reset", "pattern": "ERR"}),
    )
    .await;
    assert_eq!(q["entries"].as_array().unwrap().len(), 1);
    assert_eq!(q["entries"][0]["data"], "ERR 5\r\n");
    assert_eq!(q["summary"]["matches"], 1);
    assert_eq!(q["summary"]["rx_bytes"], 14);
    assert_eq!(q["summary"]["tx_bytes"], 4);
    assert_eq!(q["truncated"], false);

    let all = ok(
        &client,
        "log.query",
        json!({"session": "s1", "cursor": 0, "max_bytes": 6}),
    )
    .await;
    assert_eq!(all["summary"]["markers"], json!(["reset 1"]));
    assert_eq!(all["truncated"], true);
    assert!(
        u64::try_from(all["entries"].as_array().unwrap().len()).unwrap()
            < all["summary"]["entries"].as_u64().unwrap()
    );

    for (args, why) in [
        (
            json!({"session": "s1", "after_marker": "nope"}),
            "no marker",
        ),
        (
            json!({"session": "s1", "after_marker": "reset", "cursor": 0}),
            "either",
        ),
        (json!({"session": "s1", "pattern": "("}), "invalid pattern"),
        (json!({"session": "s1", "max_bytes": 0}), "max_bytes"),
    ] {
        assert!(err(&client, "log.query", args).await.contains(why), "{why}");
    }
    assert!(
        err(&client, "log.mark", json!({"session": "s1", "label": " "}))
            .await
            .contains("empty")
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines, reason = "a list")]
async fn extra_commands_are_listed_and_called() {
    let h = Harness::start().await;
    let client = h.client().await;
    ok(&client, "session.open", json!({"port": "mock0"})).await;
    let list = ok(&client, "command.list", json!({})).await;
    let names: Vec<&str> = list["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "session.rename",
            "session.auto_reconnect",
            "port.name",
            "port.detect_baud",
            "io.break"
        ]
    );
    assert_eq!(list["commands"][4]["args"]["ms"], 250);

    let call_cmd = |name: &str, args: Value| json!({"name": name, "args": args});
    ok(
        &client,
        "command.call",
        call_cmd("session.rename", json!({"session": "s1", "alias": "esp"})),
    )
    .await;
    let sessions = ok(&client, "session.list", json!({})).await;
    assert_eq!(sessions["sessions"][0]["alias"], "esp");
    ok(
        &client,
        "command.call",
        call_cmd("session.rename", json!({"session": "esp", "alias": null})),
    )
    .await;
    let r = ok(
        &client,
        "command.call",
        call_cmd(
            "session.auto_reconnect",
            json!({"session": "s1", "on": true}),
        ),
    )
    .await;
    assert_eq!(r["result"]["auto_reconnect"], true);
    ok(
        &client,
        "command.call",
        call_cmd("io.break", json!({"session": "s1"})),
    )
    .await;
    ok(
        &client,
        "command.call",
        call_cmd("io.break", json!({"session": "s1", "ms": 10})),
    )
    .await;
    assert_eq!(
        h.device("mock0").breaks(),
        [Duration::from_millis(250), Duration::from_millis(10)]
    );
    let log = ok(&client, "io.read", json!({"session": "s1"})).await;
    let marks: Vec<&str> = log["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "marker" && e["ai"] == true)
        .map(|e| e["data"].as_str().unwrap())
        .collect();
    assert_eq!(marks, ["BREAK 250 ms", "BREAK 10 ms"]);

    for (args, why) in [
        (
            call_cmd("nope", json!({"session": "s1"})),
            "unknown command",
        ),
        (call_cmd("io.break", json!({})), "args.session"),
        (
            call_cmd("io.break", json!({"session": "s1", "ms": 0})),
            "1 to 5000",
        ),
        (
            call_cmd("session.auto_reconnect", json!({"session": "s1"})),
            "true or false",
        ),
        (
            call_cmd("session.rename", json!({"session": "s1", "alias": "s2"})),
            "looks like",
        ),
        (
            call_cmd("session.rename", json!({"session": "s1", "alias": 3})),
            "non-empty",
        ),
        (call_cmd("io.break", json!({"session": "zz"})), "no session"),
    ] {
        assert!(
            err(&client, "command.call", args).await.contains(why),
            "{why}"
        );
    }
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn open_write_read_round_trip() {
    let h = Harness::start().await;
    let client = h.client().await;

    let ports = ok(&client, "port.list", json!({})).await;
    assert_eq!(ports["ports"][0]["port"], "mock0");
    assert_eq!(ports["ports"][0]["vid"], "1a86");
    assert_eq!(ports["ports"][0]["session"], Value::Null);
    assert_eq!(ports["ports"][1]["kind"], "unknown");

    let opened = ok(
        &client,
        "session.open",
        json!({"port": "mock0", "baud_rate": 921_600, "alias": "esp32"}),
    )
    .await;
    assert_eq!(opened["id"], "s1");
    assert_eq!(opened["alias"], "esp32");
    assert_eq!(opened["state"], "open");
    assert_eq!(opened["transport"], "mock");

    let ports = ok(&client, "port.list", json!({})).await;
    assert_eq!(ports["ports"][0]["session"], "s1");

    let written = ok(
        &client,
        "io.write",
        json!({"session": "esp32", "text": "AT\r\n"}),
    )
    .await;
    assert_eq!(written["bytes"], 4);
    assert_eq!(written["cursor"], 0);
    assert_eq!(written["seq"], 0);
    let device = h.device("mock0");
    assert_eq!(device.take_written(), b"AT\r\n");

    ok(
        &client,
        "io.write",
        json!({"session": "s1", "hex": "01 ff"}),
    )
    .await;
    assert_eq!(device.take_written(), [0x01, 0xff]);

    device.send(b"OK\r\n");
    let waited = ok(
        &client,
        "io.wait_for",
        json!({"session": "s1", "pattern": "OK", "cursor": 0, "timeout_ms": 2000}),
    )
    .await;
    assert_eq!(waited["matched"], true);
    assert_eq!(waited["data"], "OK");

    let read = ok(&client, "io.read", json!({"session": "s1"})).await;
    let entries = read["entries"].as_array().unwrap();
    let kinds: Vec<&str> = entries
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["tx", "tx", "rx"]);
    assert_eq!(entries[0]["data"], "AT\r\n");
    assert_eq!(entries[2]["data"], "OK\r\n");
    assert!(
        entries[2]["timestamp_us"].as_u64().unwrap()
            >= entries[0]["timestamp_us"].as_u64().unwrap()
    );
    assert_eq!(read["cursor"], 3);
    assert_eq!(read["missed"], 0);
    assert_eq!(read["more"], false);

    let hex = ok(
        &client,
        "io.read",
        json!({"session": "s1", "cursor": 1, "format": "hex"}),
    )
    .await;
    assert_eq!(hex["entries"][0]["data"], "01 ff");

    let limited = ok(&client, "io.read", json!({"session": "s1", "max_bytes": 1})).await;
    assert_eq!(
        limited["entries"].as_array().unwrap().len(),
        1,
        "at least one entry"
    );
    assert_eq!(limited["cursor"], 1);
    assert_eq!(limited["more"], true);

    let empty = ok(&client, "io.read", json!({"session": "s1", "cursor": 3})).await;
    assert_eq!(empty["entries"], json!([]));

    let sessions = ok(&client, "session.list", json!({})).await;
    assert_eq!(sessions["sessions"][0]["id"], "s1");
    assert_eq!(sessions["sessions"][0]["port"], "mock0");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn signals_are_set_read_and_logged() {
    let h = Harness::start().await;
    let client = h.client().await;
    ok(&client, "session.open", json!({"port": "mock0"})).await;
    let device = h.device("mock0");
    device.set_line_states(serialbot_core::transport::LineStates {
        cts: true,
        dsr: false,
        ri: false,
        cd: true,
    });
    let read = ok(&client, "io.signals", json!({"session": "s1"})).await;
    assert_eq!(read["dtr"], Value::Null, "never set");
    assert_eq!(read["rts_manual"], true);
    assert_eq!(read["cts"], true);
    assert_eq!(read["cd"], true);
    assert_eq!(read["input_error"], Value::Null);

    let set = ok(
        &client,
        "io.signals",
        json!({"session": "s1", "dtr": false, "rts": true}),
    )
    .await;
    assert_eq!(set["dtr"], false);
    assert_eq!(set["rts"], true);
    assert!(!device.dtr() && device.rts());
    let log = ok(&client, "io.read", json!({"session": "s1"})).await;
    let markers: Vec<&str> = log["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["data"].as_str().unwrap())
        .collect();
    assert_eq!(markers, ["DTR=0", "RTS=1"]);

    device.disconnect();
    for _ in 0..200 {
        if ok(&client, "session.list", json!({})).await["sessions"][0]["state"] == "disconnected" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        err(
            &client,
            "io.signals",
            json!({"session": "s1", "rts": false})
        )
        .await
        .contains("Disconnected")
    );
    let read = ok(&client, "io.signals", json!({"session": "s1"})).await;
    assert_eq!(read["cts"], Value::Null);
    assert!(
        read["input_error"]
            .as_str()
            .unwrap()
            .contains("Disconnected")
    );
    assert!(
        err(&client, "io.signals", json!({"session": "nope"}))
            .await
            .contains("no session")
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn send_and_expect_catches_the_reply() {
    let h = Harness::start().await;
    let client = h.client().await;
    ok(&client, "session.open", json!({"port": "mock0"})).await;
    let device = h.device("mock0");
    let responder = tokio::task::spawn_blocking(move || {
        for _ in 0..400 {
            if device.take_written() == b"VER?\n" {
                device.send(b"noise\r\nVERSION 1.2.3\r\n");
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("command never arrived");
    });
    let reply = ok(
        &client,
        "io.send_and_expect",
        json!({"session": "s1", "text": "VER?\n", "pattern": r"VERSION (\S+)", "timeout_ms": 3000}),
    )
    .await;
    responder.await.unwrap();
    assert_eq!(reply["matched"], true);
    assert_eq!(reply["data"], "VERSION 1.2.3");
    assert!(reply["seq"].as_u64().is_some());
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn waits_time_out_without_a_match() {
    let h = Harness::start().await;
    let client = h.client().await;
    ok(&client, "session.open", json!({"port": "mock0"})).await;
    let waited = ok(
        &client,
        "io.wait_for",
        json!({"session": "s1", "pattern": "never", "timeout_ms": 50}),
    )
    .await;
    assert_eq!(waited["matched"], false);
    assert_eq!(waited["data"], Value::Null);
    assert_eq!(waited["cursor"], 0);
    let expected = ok(
        &client,
        "io.send_and_expect",
        json!({"session": "s1", "hex": "00", "pattern": "never", "timeout_ms": 50, "format": "hex"}),
    )
    .await;
    assert_eq!(expected["matched"], false);
    assert_eq!(expected["cursor"], 0);
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_errors_are_reported_to_the_agent() {
    let h = Harness::start().await;
    let client = h.client().await;
    assert!(
        err(&client, "io.read", json!({"session": "s9"}))
            .await
            .contains("no session")
    );
    assert!(
        err(&client, "session.open", json!({"port": "ttyX"}))
            .await
            .contains("ttyX")
    );
    assert!(
        err(
            &client,
            "session.open",
            json!({"port": "mock0", "data_bits": 9})
        )
        .await
        .contains("data bits")
    );
    assert!(
        err(
            &client,
            "session.open",
            json!({"port": "mock0", "stop_bits": 3})
        )
        .await
        .contains("stop bits")
    );
    assert!(
        err(
            &client,
            "session.open",
            json!({"port": "mock0", "alias": "s7"})
        )
        .await
        .contains("looks like a session id")
    );

    ok(
        &client,
        "session.open",
        json!({"port": "mock0", "data_bits": 7, "parity": "even", "stop_bits": 2, "flow_control": "hardware"}),
    )
    .await;
    assert!(
        err(&client, "session.open", json!({"port": "mock0"}))
            .await
            .contains("already open")
    );
    assert!(
        err(&client, "io.write", json!({"session": "s1"}))
            .await
            .contains("`text` or `hex`")
    );
    assert!(
        err(&client, "io.write", json!({"session": "s1", "hex": "zz"}))
            .await
            .contains("invalid hex")
    );
    assert!(
        err(&client, "io.read", json!({"session": "s1", "max_bytes": 0}))
            .await
            .contains("max_bytes")
    );
    assert!(
        err(&client, "io.read", json!({"session": "s1", "cursor": 99}))
            .await
            .contains("ahead")
    );
    assert!(
        err(
            &client,
            "io.wait_for",
            json!({"session": "s1", "pattern": "("})
        )
        .await
        .contains("invalid pattern")
    );
    assert!(
        err(
            &client,
            "io.wait_for",
            json!({"session": "s1", "pattern": "x", "timeout_ms": 60001})
        )
        .await
        .contains("timeout_ms")
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_report_unknown_and_disconnected_sessions() {
    let h = Harness::start().await;
    let client = h.client().await;
    ok(&client, "session.open", json!({"port": "mock0"})).await;
    assert!(
        err(
            &client,
            "io.send_and_expect",
            json!({"session": "nope", "text": "x", "pattern": "x"})
        )
        .await
        .contains("no session")
    );

    h.device("mock0").disconnect();
    let mut state = Value::Null;
    for _ in 0..200 {
        state = ok(&client, "session.list", json!({})).await["sessions"][0]["state"].clone();
        if state == "disconnected" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(state, "disconnected");
    assert!(
        err(&client, "io.write", json!({"session": "s1", "text": "x"}))
            .await
            .contains("session is Disconnected")
    );
    assert!(
        err(
            &client,
            "io.wait_for",
            json!({"session": "s1", "pattern": "x"})
        )
        .await
        .contains("session is Disconnected")
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn port_listing_errors_are_reported() {
    let manager = Arc::new(SessionManager::new(
        Box::new(|_: &serialbot_core::transport::serial::SerialConfig| {
            Err(TransportError::NotFound("x".into()))
        }),
        Arc::new(SystemClock),
        SessionOptions::default(),
    ));
    let tools = SerialTools::new(
        manager,
        Arc::new(|| Err(TransportError::PermissionDenied("udev".into()))),
    );
    let shutdown = CancellationToken::new();
    let app = router(tools, &McpOptions::new(TOKEN).unwrap(), &shutdown);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(listener, app, shutdown.clone()));
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/mcp"))
            .auth_header(TOKEN),
    );
    let client = ClientConfig::default().serve(transport).await.unwrap();
    assert!(err(&client, "port.list", json!({})).await.contains("udev"));
    client.cancel().await.unwrap();
    shutdown.cancel();
}

/// Sends a raw HTTP/1.1 `initialize` POST and returns the status code.
async fn raw_status(addr: SocketAddr, extra_headers: &str) -> u16 {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#;
    let request = format!(
        "POST /mcp HTTP/1.1\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = vec![0u8; 64];
    let n = stream.read(&mut response).await.unwrap();
    let head = String::from_utf8_lossy(&response[..n]).into_owned();
    head.split(' ').nth(1).unwrap().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn http_requests_are_authenticated_and_validated() {
    let h = Harness::start().await;
    let host = format!("Host: 127.0.0.1:{}\r\n", h.addr.port());
    let auth = format!("Authorization: Bearer {TOKEN}\r\n");

    assert_eq!(raw_status(h.addr, &host).await, 401, "no token");
    assert_eq!(
        raw_status(
            h.addr,
            &format!("{host}Authorization: Bearer wrong-token-000000\r\n")
        )
        .await,
        401,
        "wrong token"
    );
    assert_eq!(
        raw_status(h.addr, &format!("{host}{auth}")).await,
        200,
        "valid"
    );
    assert_eq!(
        raw_status(h.addr, &format!("Host: localhost\r\n{auth}")).await,
        200,
        "localhost"
    );
    assert_eq!(
        raw_status(h.addr, &format!("Host: evil.example:9633\r\n{auth}")).await,
        403,
        "DNS rebinding: foreign Host"
    );
    assert_eq!(
        raw_status(
            h.addr,
            &format!("{host}{auth}Origin: https://evil.example\r\n")
        )
        .await,
        403,
        "browser page: any Origin"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_stdio_bridge_forwards_to_the_http_server() {
    use serialbot_mcp::bridge::{self, Bridge, BridgeError};

    let h = Harness::start().await;
    // The first candidate is closed; the bridge moves on to the app's port.
    let closed = format!(
        "http://127.0.0.1:{}/mcp",
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    );
    let upstream = bridge::connect(&[closed.clone(), h.url()], TOKEN)
        .await
        .unwrap();
    let bridged = Bridge::new(&upstream);
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn(async move {
        bridged.serve(ours).await.unwrap().waiting().await.unwrap();
    });
    let client = ClientConfig::default().serve(theirs).await.unwrap();

    let info = client.peer_info().unwrap();
    assert_eq!(info.server_info.as_ref().unwrap().name, "serialbot");
    assert!(
        info.instructions
            .as_deref()
            .unwrap()
            .contains("session.release")
    );
    let direct = h.client().await.list_all_tools().await.unwrap().len();
    assert_eq!(client.list_all_tools().await.unwrap().len(), direct);

    ok(&client, "session.open", json!({"port": "mock0"})).await;
    ok(
        &client,
        "io.write",
        json!({"session": "s1", "text": "AT\r\n"}),
    )
    .await;
    assert_eq!(h.device("mock0").take_written(), b"AT\r\n");
    // Tool errors pass through unchanged.
    assert!(
        err(&client, "io.write", json!({"session": "zz", "text": "x"}))
            .await
            .contains("no session")
    );

    client.cancel().await.unwrap();
    server.await.unwrap();
    upstream.cancel().await.unwrap();

    // A wrong token or no server: a clear error naming what was tried.
    let e = bridge::connect(&[closed.clone(), h.url()], "wrong-token-0123456789")
        .await
        .unwrap_err();
    assert!(matches!(e, BridgeError::Unreachable { .. }));
    let text = e.to_string();
    assert!(
        text.contains(&closed) && text.contains("turn the MCP server on"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn withheld_sessions_are_refused_and_ai_entries_are_flagged() {
    let h = Harness::start().await;
    let client = h.client().await;
    let opened = ok(&client, "session.open", json!({"port": "mock0"})).await;
    assert_eq!(opened["ai_access"], true);
    // Something the user sent from the window, then the agent's own writes.
    let session = h.manager.get(serialbot_core::SessionId(1)).unwrap();
    session.write(b"by hand").unwrap();
    ok(
        &client,
        "io.write",
        json!({"session": "s1", "text": "by agent"}),
    )
    .await;
    ok(&client, "io.signals", json!({"session": "s1", "dtr": true})).await;
    ok(
        &client,
        "log.mark",
        json!({"session": "s1", "label": "agent mark"}),
    )
    .await;
    let read = ok(&client, "io.read", json!({"session": "s1"})).await;
    let flags: Vec<(String, bool)> = read["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["data"].as_str().unwrap().to_owned(),
                e["ai"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        flags,
        [
            ("by hand".to_owned(), false),
            ("by agent".to_owned(), true),
            ("DTR=1".to_owned(), true),
            ("agent mark".to_owned(), true),
        ]
    );

    h.manager
        .set_ai_access(serialbot_core::SessionId(1), false)
        .unwrap();
    let listed = ok(&client, "session.list", json!({})).await;
    assert_eq!(listed["sessions"][0]["ai_access"], false);
    assert_eq!(
        listed["sessions"][0]["read_priority"], "normal",
        "mock ports are not raised"
    );
    for (tool, args) in [
        ("io.write", json!({"session": "s1", "text": "x"})),
        ("io.read", json!({"session": "s1"})),
        ("session.close", json!({"session": "s1"})),
        ("log.query", json!({"session": "s1"})),
    ] {
        assert!(
            err(&client, tool, args)
                .await
                .contains("not shared with AI"),
            "{tool}"
        );
    }
    assert!(
        h.device("mock0").take_written().ends_with(b"by agent"),
        "nothing more was sent"
    );
    h.manager
        .set_ai_access(serialbot_core::SessionId(1), true)
        .unwrap();
    ok(&client, "io.read", json!({"session": "s1"})).await;
    client.cancel().await.unwrap();
}

/// Records every action and refuses those whose detail mentions "no".
#[derive(Default)]
struct Recorder(Mutex<Vec<Action>>);

impl Guard for Recorder {
    fn approve(&self, action: Action) -> Approval<'_> {
        let refuse = action.detail.contains(r#""no""#);
        self.0.lock().unwrap().push(action);
        Box::pin(async move {
            if refuse {
                Err("the user declined".to_owned())
            } else {
                Ok(())
            }
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_guard_is_asked_before_every_change() {
    let recorder = Arc::new(Recorder::default());
    let h = Harness::start_with(Arc::clone(&recorder) as Arc<dyn Guard>).await;
    let client = h.client().await;
    let s1 = json!({"session": "s1"});
    ok(
        &client,
        "session.open",
        json!({"port": "mock0", "baud_rate": 9600}),
    )
    .await;
    ok(
        &client,
        "io.write",
        json!({"session": "s1", "text": "AT\r\n"}),
    )
    .await;
    let declined = err(&client, "io.write", json!({"session": "s1", "text": "no"})).await;
    assert!(declined.contains("the user declined"), "{declined}");
    ok(
        &client,
        "io.signals",
        json!({"session": "s1", "dtr": true, "rts": false}),
    )
    .await;
    // Reading the lines, the log and the list never asks.
    ok(&client, "io.signals", s1.clone()).await;
    ok(&client, "io.read", s1.clone()).await;
    ok(&client, "log.mark", json!({"session": "s1", "label": "x"})).await;
    ok(&client, "session.list", json!({})).await;
    let send = json!({"session": "s1", "hex": "01 02", "pattern": "OK", "timeout_ms": 20});
    ok(&client, "io.send_and_expect", send).await;
    let written = h.device("mock0").take_written();
    assert_eq!(written, b"AT\r\n\x01\x02", "a declined write sends nothing");
    ok(
        &client,
        "session.configure",
        json!({"session": "s1", "baud_rate": 115_200}),
    )
    .await;
    let call = |name: &str, args: Value| json!({"name": name, "args": args});
    let rename = call("session.rename", json!({"session": "s1", "alias": "esp"}));
    ok(&client, "command.call", rename).await;
    let auto = call(
        "session.auto_reconnect",
        json!({"session": "s1", "on": true}),
    );
    ok(&client, "command.call", auto).await;
    ok(
        &client,
        "command.call",
        call("io.break", json!({"session": "s1", "ms": 10})),
    )
    .await;
    ok(&client, "session.release", s1.clone()).await;
    ok(&client, "session.reopen", s1.clone()).await;
    ok(&client, "session.close", s1.clone()).await;

    let asked: Vec<(String, Option<u32>, String, String)> = recorder
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a.tool.clone(),
                a.session.map(|s| s.0),
                a.port.clone(),
                a.detail.clone(),
            )
        })
        .collect();
    let on = |tool: &str, detail: &str| {
        (
            tool.to_owned(),
            Some(1),
            "mock0".to_owned(),
            detail.to_owned(),
        )
    };
    assert_eq!(
        asked,
        [
            (
                "session.open".to_owned(),
                None,
                "mock0".to_owned(),
                "9600 baud".to_owned()
            ),
            on("io.write", r#""AT\r\n" (4 bytes)"#),
            on("io.write", r#""no" (2 bytes)"#),
            on("io.signals", "DTR on, RTS off"),
            on("io.send_and_expect", "01 02 (2 bytes), then wait for /OK/"),
            on("session.configure", "115200 baud"),
            on("command.call session.rename", r#"alias "esp""#),
            on("command.call session.auto_reconnect", "on"),
            on("command.call io.break", "10 ms"),
            on("session.release", ""),
            on("session.reopen", ""),
            on("session.close", ""),
        ]
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cli_uses_the_apps_session_through_remote() {
    use serialbot_core::transport::serial::SerialConfig;
    use serialbot_mcp::remote::Remote;

    let h = Harness::start().await;
    h.manager
        .open(&SerialConfig::new("mock0", 115_200), Some("board".into()))
        .unwrap();
    h.manager
        .open(&SerialConfig::new("mock1", 115_200), None)
        .unwrap()
        .close();
    let device = h.device("mock0");
    let urls = vec!["http://127.0.0.1:1/mcp".to_owned(), h.url()];
    // Inside the runtime, as `tui --mcp` would be: Remote waits on threads.
    let remote = Arc::new(Remote::connect(&urls, TOKEN).unwrap());
    assert!(Remote::connect(&urls[..1], TOKEN).is_err());
    assert!(
        remote
            .find("nope")
            .unwrap_err()
            .contains("it has mock0, mock1")
    );
    assert!(remote.find("mock1").unwrap_err().contains("not open"));
    assert_eq!(remote.find("board").unwrap(), remote.find("mock0").unwrap());
    assert!(remote.call("io.read", json!([])).is_err());
    assert!(
        remote
            .call("session.close", json!({"session": "nope"}))
            .is_err()
    );

    // Before the CLI opens it, what came earlier is not read back.
    device.send(b"old\n");
    tokio::time::sleep(Duration::from_millis(100)).await;
    tokio::task::spawn_blocking(move || {
        let from = Arc::clone(&remote);
        let cli = SessionManager::new(
            Box::new(move |c: &SerialConfig| from.open(&c.path)),
            Arc::new(SystemClock),
            SessionOptions::default(),
        );
        let session = cli.open(&SerialConfig::new("board", 9600), None).unwrap();
        assert_eq!(
            session.info().kind,
            serialbot_core::transport::TransportKind::App
        );
        let pattern = regex::bytes::Regex::new("OK").unwrap();
        let reply = std::thread::spawn({
            let device = device.clone();
            move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                let mut written = Vec::new();
                while written.is_empty() && std::time::Instant::now() < deadline {
                    written = device.take_written();
                    std::thread::sleep(Duration::from_millis(5));
                }
                device.send(b"OK\r\n");
                written
            }
        });
        let found = session
            .send_and_expect(b"AT\r", &pattern, Duration::from_secs(5), 1024)
            .unwrap();
        assert_eq!(reply.join().unwrap(), b"AT\r");
        assert!(found.is_some());
        let seen = session.read(serialbot_core::Cursor(0), 1 << 16).unwrap();
        let rx: Vec<u8> = seen
            .entries
            .iter()
            .filter_map(|e| match &e.kind {
                serialbot_core::EntryKind::Data {
                    direction: serialbot_core::Direction::Rx,
                    bytes,
                } => Some(bytes.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(rx, b"OK\r\n", "only what came after opening");
        session.set_dtr(false).unwrap();
        session.set_rts(true).unwrap();
        assert!(session.line_states().is_ok());
        session.send_break(Duration::from_millis(10)).unwrap();
        session.set_baud_rate(57_600).unwrap();
        cli.close_all();
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_name_ports_and_open_them_by_name() {
    let recorder = Arc::new(Recorder::default());
    let h = Harness::start_with(Arc::clone(&recorder) as Arc<dyn Guard>).await;
    let client = h.client().await;
    let listed = ok(&client, "port.list", json!({})).await;
    assert_eq!(listed["ports"][2]["name"], Value::Null);
    assert_eq!(listed["unbound_names"], json!([]));

    let name = |port: &str, name: Value| json!({"name": "port.name", "args": {"port": port, "name": name}});
    let named = ok(&client, "command.call", name("mock2", json!("主机"))).await;
    assert_eq!(
        named["result"],
        json!({"port": "mock2", "name": "主机", "name_binding": "serial"})
    );
    let asked = recorder.0.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        (asked.tool.as_str(), asked.port.as_str()),
        ("command.call port.name", "mock2")
    );
    let board = ok(&client, "command.call", name("mock0", json!("board"))).await;
    assert_eq!(board["result"]["name_binding"], "location");
    let taken = err(&client, "command.call", name("mock1", json!("主机"))).await;
    assert!(taken.contains("already used by mock2"), "{taken}");

    let listed = ok(&client, "port.list", json!({})).await;
    assert_eq!(listed["ports"][2]["name"], "主机");
    assert_eq!(listed["ports"][2]["name_binding"], "serial");
    assert_eq!(listed["ports"][0]["name"], "board");

    // session.open takes the name and gives the session it as its alias.
    let opened = ok(&client, "session.open", json!({"port": "主机"})).await;
    assert_eq!(
        (opened["port"].as_str(), opened["alias"].as_str()),
        (Some("mock2"), Some("主机"))
    );
    let asked = recorder.0.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        (asked.tool.as_str(), asked.port.as_str()),
        ("session.open", "mock2")
    );
    ok(
        &client,
        "io.write",
        json!({"session": "主机", "text": "AT"}),
    )
    .await;
    assert_eq!(h.device("mock2").take_written(), b"AT");
    // Opening by system name also brings the name along.
    let mock0 = ok(&client, "session.open", json!({"port": "mock0"})).await;
    assert_eq!(mock0["alias"], "board");

    // Renaming the port renames its session; removing the name too.
    ok(&client, "command.call", name("主机", json!("host"))).await;
    let sessions = ok(&client, "session.list", json!({})).await;
    assert_eq!(sessions["sessions"][0]["alias"], "host");
    let removed = ok(&client, "command.call", name("s2", Value::Null)).await;
    assert_eq!(removed["result"]["removed"], "board");
    let sessions = ok(&client, "session.list", json!({})).await;
    assert_eq!(sessions["sessions"][1]["alias"], Value::Null);

    // A second adapter with the same serial number: the name is not guessed.
    h.ports.lock().unwrap().push(ftdi("mock3", "A1"));
    let listed = ok(&client, "port.list", json!({})).await;
    assert_eq!(listed["ports"][2]["name"], Value::Null);
    assert_eq!(
        listed["unbound_names"],
        json!([{"name": "host", "last_port": "mock2", "reason": "ambiguous", "ports": ["mock2", "mock3"]}])
    );
    let ambiguous = err(&client, "session.open", json!({"port": "host"})).await;
    assert!(ambiguous.contains("mock2, mock3"), "{ambiguous}");
    // Unplugged: the name waits for its device, and can still be removed.
    h.ports
        .lock()
        .unwrap()
        .retain(|p| p.path != "mock2" && p.path != "mock3");
    let listed = ok(&client, "port.list", json!({})).await;
    assert_eq!(listed["unbound_names"][0]["reason"], "missing");
    let missing = err(&client, "session.open", json!({"port": "host"})).await;
    assert!(missing.contains("not present"), "{missing}");
    let removed = ok(&client, "command.call", name("host", Value::Null)).await;
    assert_eq!(
        removed["result"],
        json!({"port": "mock2", "name": null, "removed": "host"})
    );
    let sessions = ok(&client, "session.list", json!({})).await;
    assert_eq!(sessions["sessions"][0]["alias"], Value::Null);
    let listed = ok(&client, "port.list", json!({})).await;
    assert_eq!(listed["unbound_names"], json!([]));

    let bad = err(
        &client,
        "command.call",
        json!({"name": "port.name", "args": {"name": "x"}}),
    )
    .await;
    assert!(bad.contains("args.port is required"), "{bad}");
    let bad = err(&client, "command.call", name("mock0", json!(3))).await;
    assert!(bad.contains("args.name must be"), "{bad}");
    let gone = err(&client, "command.call", name("nowhere", json!("x"))).await;
    assert!(gone.contains("no port nowhere"), "{gone}");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_find_the_baud_rate_and_the_port_keeps_its_own() {
    let recorder = Arc::new(Recorder::default());
    let h = Harness::start_with(Arc::clone(&recorder) as Arc<dyn Guard>).await;
    let client = h.client().await;
    ok(&client, "session.open", json!({"port": "mock0"})).await;
    let device = h.device("mock0");
    let stop = CancellationToken::new();
    let (talking, stopped) = (device.clone(), stop.clone());
    let chatter = std::thread::spawn(move || {
        while !stopped.is_cancelled() {
            talking.send_at(b"boot 1.4.2 ok temp=24.3\r\n", 9600);
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let detect = |args: Value| json!({"name": "port.detect_baud", "args": args});
    let found = ok(&client, "command.call", detect(json!({"session": "s1"}))).await;
    stop.cancel();
    chatter.join().unwrap();
    let best = &found["result"]["guesses"][0];
    assert_eq!(
        (&best["baud_rate"], &best["sure"]),
        (&json!(9600), &json!(true)),
        "{found}"
    );
    assert!(best["sample"].as_str().unwrap().contains("temp=24.3"));
    assert!(found["result"]["heard_bytes"].as_u64().unwrap() > 0);
    let asked = recorder.0.lock().unwrap().last().cloned().unwrap();
    assert_eq!(asked.tool, "command.call port.detect_baud");
    // Changing the rate stays a separate, separately approved step.
    assert_eq!(device.baud_rate(), 115_200);
    assert!(device.take_written().is_empty());
    ok(
        &client,
        "session.configure",
        json!({"session": "s1", "baud_rate": 9600}),
    )
    .await;
    assert_eq!(device.baud_rate(), 9600);

    let silent = detect(json!({"session": "s1", "timeout_ms": 1000}));
    let silent = ok(&client, "command.call", silent).await;
    assert_eq!(silent["result"], json!({"guesses": [], "heard_bytes": 0}));
    for bad in [json!(0), json!(60_001), json!("soon")] {
        let args = detect(json!({"session": "s1", "timeout_ms": bad}));
        let error = err(&client, "command.call", args).await;
        assert!(error.contains("args.timeout_ms"), "{error}");
    }
    client.cancel().await.unwrap();
}
