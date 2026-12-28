// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! SerialBot desktop app: a Tauri shell whose window is one more view of the
//! sessions owned by the core's [`serialbot_core::SessionManager`]. The
//! embedded MCP server ([`mcp`]) is another view of the same sessions.
//!
//! The IPC commands below only forward to tested modules. They run off the
//! main thread (`async`) so that opening a slow port never freezes the
//! window. Changes reach the window as events (see [`watch`]):
//! `sessions-changed` carries the session list, `log-changed` the ids of
//! sessions with new log entries, `signals-changed` the line levels of one
//! session, `ports-changed` the port list after a device is plugged in or
//! removed. The same thread retries lost sessions that have auto-reconnect
//! on. `approvals-changed` carries the queue of agent actions waiting for
//! the user (see [`approval`]).

pub mod baud;
pub mod cli;
pub mod commands;
pub mod fonts;
pub mod frames;
pub mod links;
pub mod mcp;
pub mod settings;
#[cfg(windows)]
mod tray;
pub mod watch;

pub use serialbot_jobs::{export, filesend, repeat, sequence};
pub use serialbot_mcp::approval;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use commands::AppState;
use mcp::McpController;
use tauri::{Emitter, Manager};

/// How often the change detector runs (about 60 times a second).
const WATCH_INTERVAL: Duration = Duration::from_millis(16);

/// Line levels are read every this many watch ticks (about 10 times a
/// second), because reading them may cost a USB round trip.
const SIGNAL_TICKS: u32 = 6;

/// Lost sessions with auto-reconnect are retried about once a second.
const RECONNECT_TICKS: u32 = 60;

/// The port list is checked for plugged/unplugged devices about every two
/// seconds.
const PORT_TICKS: u32 = 120;

/// Thin IPC wrappers. Tauri hands command arguments over by value, and
/// async commands that borrow state must return `Result`.
#[allow(
    clippy::needless_pass_by_value,
    clippy::unnecessary_wraps,
    reason = "signatures required by tauri::command"
)]
mod ipc {
    use super::approval::{ApprovalRequest, Approvals, Decision};
    use super::baud::BaudStatus;
    use super::commands::{
        AppState, LogChunk, OpenRequest, PortDto, SessionDto, SignalStep, SignalsDto,
    };
    use super::export::{CaptureStatus, ExportFormat, ExportSummary};
    use super::filesend::FileSendStatus;
    use super::mcp::{McpController, McpStatus};
    use super::repeat::RepeatStatus;
    use super::sequence::SequenceStatus;
    use super::settings::McpSettings;

    #[tauri::command(async)]
    pub(crate) fn app_info() -> super::commands::AppInfo {
        super::commands::app_info(std::env::current_exe().ok().as_deref())
    }

    #[tauri::command(async)]
    pub(crate) fn local_addresses() -> Vec<super::commands::LocalAddressDto> {
        super::commands::local_addresses()
    }

    #[tauri::command(async)]
    pub(crate) fn list_ports(state: tauri::State<'_, AppState>) -> Result<Vec<PortDto>, String> {
        state.ports()
    }

    #[tauri::command(async)]
    pub(crate) fn port_names(
        state: tauri::State<'_, AppState>,
    ) -> Result<Vec<super::commands::PortNameDto>, String> {
        state.port_names()
    }

    #[tauri::command(async)]
    pub(crate) fn set_port_name(
        state: tauri::State<'_, AppState>,
        port: String,
        name: Option<String>,
    ) -> Result<(), String> {
        state.set_port_name(&port, name.as_deref())
    }

    #[tauri::command(async)]
    pub(crate) fn remove_port_name(
        state: tauri::State<'_, AppState>,
        name: String,
    ) -> Result<(), String> {
        state.remove_port_name(&name)
    }

    #[tauri::command(async)]
    pub(crate) fn list_sessions(
        state: tauri::State<'_, AppState>,
    ) -> Result<Vec<SessionDto>, String> {
        Ok(state.sessions())
    }

    #[tauri::command(async)]
    pub(crate) fn open_session(
        state: tauri::State<'_, AppState>,
        request: OpenRequest,
    ) -> Result<SessionDto, String> {
        state.open(&request)
    }

    #[tauri::command(async)]
    pub(crate) fn close_session(state: tauri::State<'_, AppState>, id: u32) -> Result<(), String> {
        state.close(id)
    }

    #[tauri::command(async)]
    pub(crate) fn release_session(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<(), String> {
        state.release(id)
    }

    #[tauri::command(async)]
    pub(crate) fn write_data(
        state: tauri::State<'_, AppState>,
        id: u32,
        data: Vec<u8>,
    ) -> Result<u64, String> {
        state.write(id, &data)
    }

    #[tauri::command(async)]
    pub(crate) fn read_log(
        state: tauri::State<'_, AppState>,
        id: u32,
        cursor: u64,
        max_bytes: usize,
    ) -> Result<LogChunk, String> {
        state.read(id, cursor, max_bytes)
    }

    #[tauri::command(async)]
    pub(crate) fn reconnect(state: tauri::State<'_, AppState>, id: u32) -> Result<(), String> {
        state.reconnect(id)
    }

    #[tauri::command(async)]
    pub(crate) fn set_auto_reconnect(
        state: tauri::State<'_, AppState>,
        id: u32,
        on: bool,
    ) -> Result<(), String> {
        state.set_auto_reconnect(id, on)
    }

    #[tauri::command(async)]
    pub(crate) fn set_ai_access(
        state: tauri::State<'_, AppState>,
        id: u32,
        allowed: bool,
    ) -> Result<(), String> {
        state.set_ai_access(id, allowed)
    }

    #[tauri::command(async)]
    pub(crate) fn export_log(
        state: tauri::State<'_, AppState>,
        id: u32,
        path: String,
        format: ExportFormat,
        encoding: Option<String>,
        utc_offset_min: i32,
    ) -> Result<ExportSummary, String> {
        let encoding = encoding.as_deref().unwrap_or("utf-8");
        state.export_log(id, &path, format, encoding, utc_offset_min)
    }

    #[tauri::command(async)]
    pub(crate) fn start_capture(
        state: tauri::State<'_, AppState>,
        id: u32,
        path: String,
        format: ExportFormat,
        encoding: Option<String>,
        utc_offset_min: i32,
    ) -> Result<CaptureStatus, String> {
        let encoding = encoding.as_deref().unwrap_or("utf-8");
        state.start_capture(id, &path, format, encoding, utc_offset_min)
    }

    #[tauri::command(async)]
    pub(crate) fn stop_capture(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<CaptureStatus, String> {
        Ok(state.stop_capture(id))
    }

    #[tauri::command(async)]
    pub(crate) fn capture_status(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<CaptureStatus, String> {
        Ok(state.capture_status(id))
    }

    #[tauri::command(async)]
    pub(crate) fn start_baud_search(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<BaudStatus, String> {
        state.start_baud_search(id)
    }

    #[tauri::command(async)]
    pub(crate) fn stop_baud_search(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<BaudStatus, String> {
        Ok(state.stop_baud_search(id))
    }

    #[tauri::command(async)]
    pub(crate) fn baud_search_status(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<BaudStatus, String> {
        Ok(state.baud_search_status(id))
    }

    #[tauri::command(async)]
    pub(crate) fn set_baud_rate(
        state: tauri::State<'_, AppState>,
        id: u32,
        baud_rate: u32,
    ) -> Result<(), String> {
        state.set_baud_rate(id, baud_rate)
    }

    #[tauri::command(async)]
    pub(crate) fn start_repeat(
        state: tauri::State<'_, AppState>,
        id: u32,
        data: Vec<u8>,
        interval_ms: u64,
        count: Option<u32>,
    ) -> Result<RepeatStatus, String> {
        state.start_repeat(id, data, interval_ms, count)
    }

    #[tauri::command(async)]
    pub(crate) fn stop_repeat(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<RepeatStatus, String> {
        Ok(state.stop_repeat(id))
    }

    #[tauri::command(async)]
    pub(crate) fn repeat_status(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<RepeatStatus, String> {
        Ok(state.repeat_status(id))
    }

    #[tauri::command(async)]
    #[allow(clippy::too_many_arguments, reason = "one IPC call's fields")]
    pub(crate) fn start_sequence(
        state: tauri::State<'_, AppState>,
        id: u32,
        name: String,
        script: String,
        ending: String,
        encoding: String,
        runs: Option<u32>,
        stop_on_fail: bool,
        gap_ms: u64,
    ) -> Result<SequenceStatus, String> {
        state.start_sequence(
            id,
            &name,
            &script,
            &ending,
            &encoding,
            runs,
            stop_on_fail,
            gap_ms,
        )
    }

    #[tauri::command(async)]
    pub(crate) fn stop_sequence(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<SequenceStatus, String> {
        Ok(state.stop_sequence(id))
    }

    #[tauri::command(async)]
    pub(crate) fn sequence_status(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<SequenceStatus, String> {
        Ok(state.sequence_status(id))
    }

    #[tauri::command(async)]
    pub(crate) fn protocols(
        state: tauri::State<'_, AppState>,
    ) -> Vec<crate::commands::ProtocolDto> {
        state.protocols()
    }

    #[tauri::command(async)]
    pub(crate) fn protocol_source(
        state: tauri::State<'_, AppState>,
        id: String,
    ) -> Result<crate::commands::ProtocolSource, String> {
        state.protocol_source(&id)
    }

    #[tauri::command(async)]
    pub(crate) fn preview_protocol(
        state: tauri::State<'_, AppState>,
        text: String,
        hex: String,
        lang: String,
    ) -> Result<Vec<serialbot_decode::Frame>, String> {
        state.preview_protocol(&text, &hex, &lang)
    }

    #[tauri::command(async)]
    pub(crate) fn system_fonts() -> crate::fonts::FontList {
        crate::fonts::system()
    }

    #[tauri::command(async)]
    pub(crate) fn protocol_templates(
        state: tauri::State<'_, AppState>,
        lang: String,
    ) -> Vec<crate::commands::TemplateDto> {
        state.protocol_templates(&lang)
    }

    #[tauri::command(async)]
    pub(crate) fn frame_form(
        state: tauri::State<'_, AppState>,
        text: String,
    ) -> Result<Vec<serialbot_decode::custom::FormField>, String> {
        state.frame_form(&text)
    }

    #[tauri::command(async)]
    pub(crate) fn build_frame(
        state: tauri::State<'_, AppState>,
        text: String,
        values: std::collections::BTreeMap<String, String>,
        lang: String,
    ) -> Result<crate::commands::BuiltFrame, String> {
        state.build_frame(&text, &values, &lang)
    }

    #[tauri::command(async)]
    pub(crate) fn save_protocol(
        state: tauri::State<'_, AppState>,
        name: String,
        text: String,
    ) -> Result<String, String> {
        state.save_protocol(&name, &text)
    }

    #[tauri::command(async)]
    pub(crate) fn open_protocols_dir(state: tauri::State<'_, AppState>) -> Result<String, String> {
        let dir = state.ensure_protocols_dir()?;
        open::that_detached(&dir).map_err(|e| e.to_string())?;
        Ok(dir.display().to_string())
    }

    #[tauri::command(async)]
    pub(crate) fn read_frames(
        state: tauri::State<'_, AppState>,
        id: u32,
        protocol: String,
        lang: String,
        after: u64,
        max: usize,
    ) -> Result<crate::frames::FramesChunk, String> {
        state.read_frames(id, &protocol, &lang, after, max)
    }

    #[tauri::command(async)]
    pub(crate) fn send_file(
        state: tauri::State<'_, AppState>,
        id: u32,
        path: String,
        chunk: usize,
        delay_ms: u64,
        protocol: Option<String>,
    ) -> Result<FileSendStatus, String> {
        state.send_file(id, &path, chunk, delay_ms, protocol.as_deref())
    }

    #[tauri::command(async)]
    pub(crate) fn stop_file_send(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<FileSendStatus, String> {
        Ok(state.stop_file_send(id))
    }

    #[tauri::command(async)]
    pub(crate) fn file_send_status(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<FileSendStatus, String> {
        Ok(state.file_send_status(id))
    }

    #[tauri::command(async)]
    pub(crate) fn encode_text(
        state: tauri::State<'_, AppState>,
        text: String,
        encoding: String,
    ) -> Result<Vec<u8>, String> {
        state.encode_text(&text, &encoding)
    }

    #[tauri::command(async)]
    pub(crate) fn signals(
        state: tauri::State<'_, AppState>,
        id: u32,
    ) -> Result<SignalsDto, String> {
        state.signals(id)
    }

    #[tauri::command(async)]
    pub(crate) fn set_signals(
        state: tauri::State<'_, AppState>,
        id: u32,
        dtr: Option<bool>,
        rts: Option<bool>,
    ) -> Result<SignalsDto, String> {
        state.set_signals(id, dtr, rts)
    }

    #[tauri::command(async)]
    pub(crate) fn run_signals(
        state: tauri::State<'_, AppState>,
        id: u32,
        steps: Vec<SignalStep>,
    ) -> Result<SignalsDto, String> {
        state.run_signals(id, &steps)
    }

    #[tauri::command(async)]
    pub(crate) fn open_link(url: String) -> Result<(), String> {
        crate::links::open(&url)
    }

    #[tauri::command(async)]
    pub(crate) fn send_break(
        state: tauri::State<'_, AppState>,
        id: u32,
        ms: u32,
    ) -> Result<(), String> {
        state.send_break(id, ms)
    }

    #[tauri::command]
    pub(crate) async fn mcp_status(
        mcp: tauri::State<'_, McpController>,
    ) -> Result<McpStatus, String> {
        Ok(mcp.status().await)
    }

    #[tauri::command]
    pub(crate) async fn mcp_apply(
        mcp: tauri::State<'_, McpController>,
        settings: McpSettings,
    ) -> Result<McpStatus, String> {
        mcp.apply(settings).await
    }

    #[tauri::command]
    pub(crate) async fn pending_approvals(
        approvals: tauri::State<'_, std::sync::Arc<Approvals>>,
    ) -> Result<Vec<ApprovalRequest>, String> {
        Ok(approvals.pending())
    }

    #[tauri::command]
    pub(crate) async fn answer_approval(
        approvals: tauri::State<'_, std::sync::Arc<Approvals>>,
        id: u64,
        decision: Decision,
    ) -> Result<(), String> {
        approvals.answer(id, decision)
    }

    #[tauri::command]
    pub(crate) async fn mcp_client_config(
        mcp: tauri::State<'_, McpController>,
        client: String,
    ) -> Result<crate::mcp::ClientConfig, String> {
        let dirs = dirs::config_dir()
            .zip(dirs::home_dir())
            .map(|(config, home)| serialbot_mcp::clients::Dirs { config, home });
        mcp.client_config(&client, dirs.as_ref(), crate::cli::launcher())
            .await
    }

    #[tauri::command]
    pub(crate) async fn mcp_regenerate_token(
        mcp: tauri::State<'_, McpController>,
    ) -> Result<McpStatus, String> {
        mcp.regenerate_token().await
    }
}

/// Background thread that turns detected changes into window events.
struct Watcher {
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Watcher {
    fn start(handle: tauri::AppHandle, manager: Arc<serialbot_core::SessionManager>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let mut detector = watch::ChangeDetector::default();
            let mut tick = 0u32;
            while !flag.load(Ordering::Relaxed) {
                let changes = detector.poll(&manager);
                // Emitting fails only while the window is gone; the window
                // reloads the full state when it comes back.
                if let Some(sessions) = changes.sessions {
                    #[cfg(windows)]
                    tray::sessions_changed(&handle);
                    let _ = handle.emit("sessions-changed", sessions);
                }
                if !changes.logs.is_empty() {
                    let _ = handle.emit("log-changed", changes.logs);
                }
                if tick.is_multiple_of(RECONNECT_TICKS) {
                    // Reconnected sessions show up as state changes.
                    manager.reconnect_lost();
                }
                if tick.is_multiple_of(PORT_TICKS)
                    && let Some(ports) = detector.poll_ports(handle.state::<AppState>().ports())
                {
                    let _ = handle.emit("ports-changed", ports);
                }
                if tick.is_multiple_of(SIGNAL_TICKS) {
                    for signals in detector.poll_signals(&manager) {
                        let _ = handle.emit("signals-changed", signals);
                    }
                }
                tick = tick.wrapping_add(1);
                std::thread::sleep(WATCH_INTERVAL);
            }
        });
        Self {
            stop,
            thread: Mutex::new(Some(thread)),
        }
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            // A panicked watcher has nothing to clean up.
            let _ = thread.join();
        }
    }
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let state = app.state::<AppState>();
    let manager = Arc::clone(state.manager());
    let lister = Arc::clone(state.port_lister());
    let config = app.path().app_config_dir()?;
    #[cfg(windows)]
    tray::setup(app, &config);
    let protocols = serialbot_decode::custom::folder(&config);
    state.set_protocols_dir(protocols.clone());
    state.set_names(Arc::new(serialbot_core::names::NameBook::open(
        config.join(serialbot_core::names::FILE_NAME),
    )));
    let path = config.join("mcp.json");
    let (settings, note) = match settings::load(&path) {
        Ok(loaded) => loaded,
        Err(e) => (settings::McpSettings::new_default()?, Some(e)),
    };
    let handle = app.handle().clone();
    let approvals = Arc::new(approval::Approvals::new(
        approval::DEFAULT_TIMEOUT,
        Box::new(move |queue| {
            let _ = handle.emit("approvals-changed", queue);
        }),
    ));
    app.manage(Arc::clone(&approvals));
    let handle = app.handle().clone();
    app.manage(
        McpController::new(
            Arc::clone(&manager),
            Arc::clone(&lister),
            approvals,
            settings,
            Some(path),
            note,
        )
        .with_protocols_dir(protocols)
        .with_names(state.names())
        .with_listener(Box::new(move |status| {
            #[cfg(windows)]
            tray::mcp_changed(&handle, status.running);
            let _ = handle.emit("mcp-changed", status);
        })),
    );
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        handle.state::<McpController>().start_if_enabled().await;
    });
    app.manage(Watcher::start(app.handle().clone(), manager));
    Ok(())
}

/// Label of the main window. The other windows (command list, one window per
/// session) only show what it manages.
pub const MAIN_WINDOW: &str = "main";

/// Whether closing the window with this label ends the app. Only the main
/// window does: once it is gone, the other windows would keep the ports open
/// with no way to open new ones.
pub fn ends_app(label: &str) -> bool {
    label == MAIN_WINDOW
}

/// Runs until exit. Hiding the main window in the Windows tray keeps MCP
/// and open sessions alive. Quitting shuts them down.
pub fn run() -> Result<(), tauri::Error> {
    let context = tauri::generate_context!();
    #[cfg(windows)]
    let context = {
        let mut context = context;
        // Wait for tray setup before showing the main window to avoid a flash.
        for window in &mut context.config_mut().app.windows {
            if window.label == MAIN_WINDOW {
                window.visible = false;
            }
        }
        context
    };
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(|window, event| {
            #[cfg(windows)]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                tray::on_close(window, api);
            }
            if matches!(event, tauri::WindowEvent::Destroyed) && ends_app(window.label()) {
                window.app_handle().exit(0);
            }
        })
        .manage(AppState::with_serial_ports())
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            #[cfg(windows)]
            tray::tray_preferences,
            ipc::list_ports,
            ipc::port_names,
            ipc::set_port_name,
            ipc::remove_port_name,
            ipc::local_addresses,
            ipc::app_info,
            ipc::list_sessions,
            ipc::open_session,
            ipc::close_session,
            ipc::release_session,
            ipc::write_data,
            ipc::read_log,
            ipc::send_file,
            ipc::stop_file_send,
            ipc::file_send_status,
            ipc::encode_text,
            ipc::reconnect,
            ipc::set_auto_reconnect,
            ipc::set_ai_access,
            ipc::export_log,
            ipc::start_capture,
            ipc::stop_capture,
            ipc::capture_status,
            ipc::start_baud_search,
            ipc::stop_baud_search,
            ipc::baud_search_status,
            ipc::set_baud_rate,
            ipc::start_repeat,
            ipc::stop_repeat,
            ipc::repeat_status,
            ipc::protocols,
            ipc::open_protocols_dir,
            ipc::protocol_source,
            ipc::preview_protocol,
            ipc::system_fonts,
            ipc::protocol_templates,
            ipc::frame_form,
            ipc::build_frame,
            ipc::save_protocol,
            ipc::read_frames,
            ipc::start_sequence,
            ipc::stop_sequence,
            ipc::sequence_status,
            ipc::signals,
            ipc::set_signals,
            ipc::run_signals,
            ipc::send_break,
            ipc::open_link,
            ipc::mcp_status,
            ipc::mcp_apply,
            ipc::mcp_regenerate_token,
            ipc::mcp_client_config,
            ipc::pending_approvals,
            ipc::answer_approval
        ])
        .build(context)?;
    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            handle.state::<Watcher>().stop();
            tauri::async_runtime::block_on(handle.state::<McpController>().stop());
            handle.state::<AppState>().shutdown();
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_main_window_ends_the_app() {
        assert!(ends_app(MAIN_WINDOW));
        for label in ["commands", "session-1", "session-12", ""] {
            assert!(!ends_app(label), "{label}");
        }
    }
}
