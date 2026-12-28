// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Windows notification area. Hiding a window never releases a port.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serialbot_core::{SessionState, transport::TransportKind};
use tauri::{
    AppHandle, Manager,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::{MAIN_WINDOW, commands::AppState};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "SerialBot";

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Preferences {
    start_hidden: bool,
    close_to_tray: bool,
    // Read from Windows. None means the switch is unavailable for this copy.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    launch_at_login: Option<bool>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Change {
    StartHidden(bool),
    CloseToTray(bool),
    LaunchAtLogin(bool),
}

fn load(path: &Path) -> Preferences {
    std::fs::read(path)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

fn save(path: &Path, prefs: &mut Preferences, change: Change) -> std::io::Result<()> {
    let mut next = *prefs;
    match change {
        Change::StartHidden(enabled) => next.start_hidden = enabled,
        Change::CloseToTray(enabled) => next.close_to_tray = enabled,
        Change::LaunchAtLogin(enabled) => {
            login(Some(enabled))?;
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_vec_pretty(&next)?)?;
    *prefs = next;
    Ok(())
}

// A missing entry can be created. Never replace or remove another copy's entry.
fn login_enabled(entry: std::io::Result<String>, cmd: &str) -> std::io::Result<bool> {
    match entry {
        Ok(value) if value == cmd => Ok(true),
        Ok(_) => Err(std::io::ErrorKind::AlreadyExists.into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn login(change: Option<bool>) -> std::io::Result<bool> {
    let exe = std::env::current_exe()?;
    if crate::cli::is_packaged(&exe) {
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    let cmd = format!("\"{}\"", exe.display());
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let entry = user
        .open_subkey(RUN)
        .and_then(|key| key.get_value::<String, _>(VALUE));
    let enabled = login_enabled(entry, &cmd)?;
    if let Some(on) = change
        && on != enabled
    {
        let (key, _) = user.create_subkey(RUN)?;
        if on {
            key.set_value(VALUE, &cmd)?;
        } else {
            key.delete_value(VALUE)?;
        }
        return Ok(on);
    }
    Ok(enabled)
}

#[derive(Clone, Copy, Default)]
struct Status {
    chinese: bool,
    listening: bool,
    ports: usize,
}

impl Status {
    fn text(self) -> String {
        let Self {
            chinese,
            listening,
            ports,
        } = self;
        if chinese {
            let state = if listening {
                "正在监听"
            } else {
                "未监听"
            };
            format!("MCP {state} · 已打开 {ports} 个串口")
        } else {
            let state = if listening {
                "listening"
            } else {
                "not listening"
            };
            let noun = if ports == 1 { "port" } else { "ports" };
            format!("MCP {state} · {ports} serial {noun} open")
        }
    }
}

struct Tray {
    prefs: Mutex<Preferences>,
    path: PathBuf,
    status: Mutex<Status>,
    icon: TrayIcon,
    summary: MenuItem<tauri::Wry>,
    show: MenuItem<tauri::Wry>,
    hide: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

impl Tray {
    fn update(&self, change: impl FnOnce(&mut Status)) {
        let status = {
            let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
            change(&mut status);
            *status
        };
        let text = status.text();
        let _ = self.summary.set_text(&text);
        let _ = self.icon.set_tooltip(Some(format!("SerialBot\n{text}")));
    }
}

// Queue updates instead of blocking the watcher or the server on the UI
// thread: shutdown joins the watcher and stops the server on that thread.
fn update(app: &AppHandle, change: impl FnOnce(&mut Status) + Send + 'static) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.try_state::<Tray>() {
            tray.update(change);
        }
    });
}

pub(crate) fn mcp_changed(app: &AppHandle, listening: bool) {
    update(app, move |s| s.listening = listening);
}

pub(crate) fn sessions_changed(app: &AppHandle) {
    let ports = app
        .state::<AppState>()
        .manager()
        .list()
        .iter()
        .filter(|entry| {
            entry.info.kind == TransportKind::Serial
                && !entry.released
                && entry.state == SessionState::Open
        })
        .count();
    update(app, move |s| s.ports = ports);
}

#[tauri::command]
#[allow(
    clippy::needless_pass_by_value,
    reason = "signature required by tauri::command"
)]
pub(crate) fn tray_preferences(
    window: tauri::Window,
    language: &str,
    change: Option<Change>,
) -> Result<Preferences, String> {
    if window.label() != MAIN_WINDOW {
        return Err("Only the main window can change tray settings".into());
    }
    let tray = window.try_state::<Tray>().ok_or("Tray unavailable")?;
    let zh = language == "zh";
    let _ = tray
        .show
        .set_text(if zh { "显示窗口" } else { "Show SerialBot" });
    let _ = tray.hide.set_text(if zh {
        "收起到托盘"
    } else {
        "Hide to tray"
    });
    let _ = tray.quit.set_text(if zh {
        "退出 SerialBot"
    } else {
        "Quit SerialBot"
    });
    tray.update(|s| s.chinese = zh);
    let mut prefs = tray.prefs.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(change) = change {
        save(&tray.path, &mut prefs, change).map_err(|e| e.to_string())?;
    }
    Ok(Preferences {
        launch_at_login: login(None).ok(),
        ..*prefs
    })
}

fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub(crate) fn on_close(window: &tauri::Window, api: &tauri::CloseRequestApi) {
    if window.label() == MAIN_WINDOW
        && let Some(tray) = window.try_state::<Tray>()
        && tray
            .prefs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .close_to_tray
        && window.hide().is_ok()
    {
        api.prevent_close();
    }
}

fn install(app: &tauri::App, path: PathBuf, prefs: Preferences) -> tauri::Result<()> {
    let summary = MenuItem::new(app, Status::default().text(), false, None::<&str>)?;
    let show_item = MenuItem::with_id(app, "tray-show", "Show SerialBot", true, None::<&str>)?;
    let hide = MenuItem::with_id(app, "tray-hide", "Hide to tray", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "tray-quit", "Quit SerialBot", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&summary, &separator, &show_item, &hide, &quit])?;
    let icon = app
        .default_window_icon()
        .ok_or_else(|| std::io::Error::other("Missing tray icon"))?;
    let icon = TrayIconBuilder::new()
        .icon(icon.clone())
        .menu(&menu)
        .tooltip("SerialBot")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-show" => show(app),
            "tray-hide" => {
                if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                    let _ = window.hide();
                }
            }
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    app.manage(Tray {
        prefs: Mutex::new(prefs),
        path,
        status: Mutex::default(),
        icon,
        summary,
        show: show_item,
        hide,
        quit,
    });
    Ok(())
}

pub(crate) fn setup(app: &tauri::App, config: &Path) {
    let path = config.join("tray.json");
    let prefs = load(&path);
    // Even a missing icon must leave the user a way back to the window.
    if install(app, path, prefs).is_err() || !prefs.start_hidden {
        show(app.handle());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::tests::TempDir;

    #[test]
    fn tray_actions_are_opt_in_and_persist_independently() {
        let dir = TempDir::new("tray");
        let path = dir.0.join("tray.json");
        let mut prefs = load(&path);
        assert_eq!(prefs, Preferences::default());
        save(&path, &mut prefs, Change::StartHidden(true)).unwrap();
        assert!(load(&path).start_hidden);
        assert!(!load(&path).close_to_tray);
        save(&path, &mut prefs, Change::CloseToTray(true)).unwrap();
        save(&path, &mut prefs, Change::StartHidden(false)).unwrap();
        assert!(!load(&path).start_hidden);
        assert!(load(&path).close_to_tray);
        assert!(save(&dir.0, &mut prefs, Change::CloseToTray(false)).is_err());
        assert!(prefs.close_to_tray);
        std::fs::write(&path, b"bad json").unwrap();
        assert_eq!(load(&path), Preferences::default());
    }

    #[test]
    fn login_changes_only_apply_to_this_copy() {
        use std::io::ErrorKind;
        let cmd = r#""C:\Program Files\SerialBot\serialbot.exe""#;
        assert!(!login_enabled(Err(ErrorKind::NotFound.into()), cmd).unwrap());
        assert!(login_enabled(Ok(cmd.into()), cmd).unwrap());
        assert_eq!(
            login_enabled(Ok(r#""D:\serialbot.exe""#.into()), cmd)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(
            login_enabled(Err(ErrorKind::PermissionDenied.into()), cmd)
                .unwrap_err()
                .kind(),
            ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn tray_summary_tracks_language_listener_and_count() {
        let mut s = Status::default();
        assert_eq!(s.text(), "MCP not listening · 0 serial ports open");
        s.listening = true;
        s.ports = 1;
        assert_eq!(s.text(), "MCP listening · 1 serial port open");
        s.chinese = true;
        s.ports = 2;
        assert_eq!(s.text(), "MCP 正在监听 · 已打开 2 个串口");
    }
}
