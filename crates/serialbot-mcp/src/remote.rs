// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Ports the running app holds, reached through its MCP server.
//!
//! A serial port has one owner. When the app has it open, `serialbot-cli`
//! cannot open it too, but it can use the app's session over the same MCP
//! server agents use: [`Remote::open`] gives a [`Connection`] whose reads
//! poll `io.read` and whose writes, lines and BREAK go through `io.write`,
//! `io.signals` and `io.break`. The app owns the port, keeps the log and
//! asks before each change, as it does for an agent.

use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, ClientConfig};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use serialbot_core::transport::{
    Capabilities, Connection, LineStates, TransportControl, TransportError, TransportInfo,
    TransportKind, TransportReader,
};

use crate::bridge::{BridgeError, connect};

/// How long a read waits before asking the app again.
const POLL: Duration = Duration::from_millis(20);

/// Payload asked for per read.
const READ_BYTES: usize = 65_536;

/// A connection to the app's MCP server, shared by the sessions opened
/// through it.
pub struct Remote {
    runtime: Option<tokio::runtime::Runtime>,
    service: RunningService<RoleClient, ClientConfig>,
}

impl Drop for Remote {
    fn drop(&mut self) {
        // Dropping a runtime waits for its threads, which panics inside
        // another runtime; the connection has nothing left to finish.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote").finish_non_exhaustive()
    }
}

impl Remote {
    /// Connects to the first of `urls` that accepts `token` (see
    /// [`connect`]), on a runtime of its own.
    pub fn connect(urls: &[String], token: &str) -> Result<Self, BridgeError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| BridgeError::Stdio(e.to_string()))?;
        match block_on(&runtime, connect(urls, token)) {
            Ok(service) => Ok(Self {
                runtime: Some(runtime),
                service,
            }),
            Err(e) => {
                runtime.shutdown_background();
                Err(e)
            }
        }
    }

    /// Calls `tool` with `args` (an object) and returns its structured
    /// result. A refused call, a tool error and a lost connection come back
    /// as the message to show.
    pub fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        let Value::Object(args) = args else {
            return Err("arguments must be an object".into());
        };
        let request = CallToolRequestParams::new(tool.to_owned()).with_arguments(args);
        let Some(runtime) = &self.runtime else {
            return Err("SerialBot did not answer: closed".into());
        };
        let result = block_on(runtime, self.service.peer().call_tool(request))
            .map_err(|e| format!("SerialBot did not answer: {e}"))?;
        if result.is_error == Some(true) {
            let text = result
                .content
                .iter()
                .filter_map(|c| c.as_text().map(|t| t.text.clone()))
                .collect::<Vec<_>>()
                .join(" ");
            return Err(text);
        }
        Ok(result.structured_content.unwrap_or(Value::Null))
    }

    /// The app's session on `name`, a port (`COM3`, `/dev/ttyUSB0`) or a
    /// session's alias: its id, or why there is none (no such session, or
    /// its port is not open in the app).
    pub fn find(&self, name: &str) -> Result<String, String> {
        let list = self.call("session.list", json!({}))?;
        let sessions = list["sessions"].as_array().cloned().unwrap_or_default();
        let found = sessions
            .iter()
            .find(|s| s["alias"].as_str() == Some(name) || s["port"].as_str() == Some(name));
        let Some(session) = found else {
            let open: Vec<String> = sessions
                .iter()
                .filter_map(|s| s["port"].as_str().map(str::to_owned))
                .collect();
            return Err(if open.is_empty() {
                format!("SerialBot has no session on {name}; open the port in the app first")
            } else {
                format!(
                    "SerialBot has no session on {name}; it has {}",
                    open.join(", ")
                )
            });
        };
        if session["state"].as_str() != Some("open") {
            return Err(format!(
                "{name} is not open in SerialBot ({})",
                session["state"].as_str().unwrap_or("closed")
            ));
        }
        session["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "SerialBot sent a session without an id".into())
    }

    /// A connection to the app's session on `name` (see [`Remote::find`]).
    /// Reading starts with what arrives from now on; data the CLI or anyone
    /// else sends is not read back.
    pub fn open(self: &Arc<Self>, name: &str) -> Result<Connection, TransportError> {
        let id = self.find(name).map_err(TransportError::NotFound)?;
        // Apps before `from_end` read from the start: skip to the end then.
        let mut cursor = 0;
        loop {
            let read = self
                .call(
                    "io.read",
                    json!({"session": id, "cursor": cursor, "from_end": true, "max_bytes": READ_BYTES}),
                )
                .map_err(TransportError::NotFound)?;
            cursor = read["cursor"].as_u64().unwrap_or(cursor);
            if read["more"] != true {
                break;
            }
        }
        Ok(Connection {
            info: TransportInfo {
                kind: TransportKind::App,
                name: name.to_owned(),
                capabilities: Capabilities {
                    output_signals: true,
                    manual_rts: true,
                    input_signals: true,
                    send_break: true,
                    live_baud_rate: true,
                },
            },
            reader: Box::new(Reader {
                remote: Arc::clone(self),
                session: id.clone(),
                cursor,
                pending: Vec::new(),
            }),
            control: Box::new(Control {
                remote: Arc::clone(self),
                session: id,
            }),
        })
    }
}

/// Runs `future` to completion on `runtime`. Inside another runtime (where
/// `block_on` would panic) it waits on a thread of its own.
fn block_on<F>(runtime: &tokio::runtime::Runtime, future: F) -> F::Output
where
    F: std::future::Future + Send,
    F::Output: Send,
{
    if tokio::runtime::Handle::try_current().is_err() {
        return runtime.block_on(future);
    }
    std::thread::scope(|s| {
        s.spawn(|| runtime.block_on(future))
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Bytes of a hex string such as `"0a ff"`.
fn unhex(text: &str) -> Vec<u8> {
    text.split_whitespace()
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

/// A tool failure as a transport error: a lost app means the "device" is gone.
fn failed(message: String) -> TransportError {
    if message.starts_with("SerialBot did not answer") {
        TransportError::Disconnected
    } else {
        TransportError::Io(std::io::Error::other(message))
    }
}

struct Reader {
    remote: Arc<Remote>,
    session: String,
    cursor: u64,
    pending: Vec<u8>,
}

impl TransportReader for Reader {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
        if self.pending.is_empty() {
            let out = self
                .remote
                .call(
                    "io.read",
                    json!({
                        "session": self.session,
                        "cursor": self.cursor,
                        "max_bytes": READ_BYTES,
                        "format": "hex",
                    }),
                )
                .map_err(|_| TransportError::Disconnected)?;
            self.cursor = out["cursor"].as_u64().unwrap_or(self.cursor);
            for entry in out["entries"].as_array().into_iter().flatten() {
                if entry["kind"] == "rx" {
                    self.pending
                        .extend(unhex(entry["data"].as_str().unwrap_or_default()));
                }
            }
            if self.pending.is_empty() {
                std::thread::sleep(POLL);
                return Ok(0);
            }
        }
        let n = self.pending.len().min(buf.len());
        buf[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }
}

struct Control {
    remote: Arc<Remote>,
    session: String,
}

impl Control {
    fn call(&self, tool: &str, mut args: Value) -> Result<Value, TransportError> {
        args["session"] = json!(self.session);
        self.remote.call(tool, args).map_err(failed)
    }

    fn command(&self, name: &str, args: Value) -> Result<Value, TransportError> {
        let mut args = args;
        args["session"] = json!(self.session);
        self.remote
            .call("command.call", json!({"name": name, "args": args}))
            .map_err(failed)
    }
}

impl TransportControl for Control {
    fn write_all(&mut self, data: &[u8]) -> Result<(), TransportError> {
        let hex: Vec<String> = data.iter().map(|b| format!("{b:02x}")).collect();
        self.call("io.write", json!({"hex": hex.join(" ")}))
            .map(drop)
    }

    fn set_dtr(&mut self, level: bool) -> Result<(), TransportError> {
        self.call("io.signals", json!({"dtr": level})).map(drop)
    }

    fn set_rts(&mut self, level: bool) -> Result<(), TransportError> {
        self.call("io.signals", json!({"rts": level})).map(drop)
    }

    fn line_states(&mut self) -> Result<LineStates, TransportError> {
        let out = self.call("io.signals", json!({}))?;
        let line = |name: &str| out[name].as_bool().unwrap_or(false);
        Ok(LineStates {
            cts: line("cts"),
            dsr: line("dsr"),
            ri: line("ri"),
            cd: line("cd"),
        })
    }

    fn send_break(&mut self, duration: Duration) -> Result<(), TransportError> {
        let ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.command("io.break", json!({"ms": ms})).map(drop)
    }

    fn set_baud_rate(&mut self, baud_rate: u32) -> Result<(), TransportError> {
        self.call("session.configure", json!({"baud_rate": baud_rate}))
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_errors() {
        assert_eq!(unhex("0a ff 00"), [0x0a, 0xff, 0x00]);
        assert_eq!(unhex(" zz 01 "), [0x01]);
        assert!(matches!(
            failed("SerialBot did not answer: gone".into()),
            TransportError::Disconnected
        ));
        assert!(matches!(failed("refused".into()), TransportError::Io(_)));
    }
}
