use crate::config::Config;
use crate::output::fmt_bytes;
use crate::runtime::{self, ModeDef, RuntimeState};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::process::Command;
use std::time::Duration;
use tray_icon::menu::{IsMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone)]
pub enum TrayEvent {
    Open,
    Status,
    Mode(String),
    Quit,
}

pub struct Tray {
    tray: TrayIcon,
    open_id: MenuId,
    status_id: MenuId,
    quit_id: MenuId,
    mode_ids: HashMap<MenuId, String>,
}

impl Tray {
    pub fn new(cfg: &Config, active: &ModeDef, state: Option<&RuntimeState>) -> Result<Self> {
        let built = build_menu(cfg, active)?;
        let icon = load_icon()?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(built.menu))
            .with_icon(icon)
            .with_tooltip(tooltip(state, active))
            .with_menu_on_left_click(true)
            .build()
            .context("cannot create system tray icon")?;

        Ok(Self {
            tray,
            open_id: built.open_id,
            status_id: built.status_id,
            quit_id: built.quit_id,
            mode_ids: built.mode_ids,
        })
    }

    pub fn rebuild(&mut self, cfg: &Config, active: &ModeDef) -> Result<()> {
        let built = build_menu(cfg, active)?;
        self.tray.set_menu(Some(Box::new(built.menu)));
        self.open_id = built.open_id;
        self.status_id = built.status_id;
        self.quit_id = built.quit_id;
        self.mode_ids = built.mode_ids;
        Ok(())
    }

    pub fn poll(&self) -> Vec<TrayEvent> {
        pump_events();
        let mut events = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.open_id {
                events.push(TrayEvent::Open);
            } else if event.id == self.status_id {
                events.push(TrayEvent::Status);
            } else if event.id == self.quit_id {
                events.push(TrayEvent::Quit);
            } else if let Some(mode) = self.mode_ids.get(&event.id) {
                events.push(TrayEvent::Mode(mode.clone()));
            }
        }
        events
    }

    pub fn update_tooltip(&self, state: Option<&RuntimeState>, active: &ModeDef) {
        let _ = self.tray.set_tooltip(Some(tooltip(state, active)));
    }
}

struct BuiltMenu {
    menu: Menu,
    open_id: MenuId,
    status_id: MenuId,
    quit_id: MenuId,
    mode_ids: HashMap<MenuId, String>,
}

fn build_menu(cfg: &Config, active: &ModeDef) -> Result<BuiltMenu> {
    let menu = Menu::new();
    let open = MenuItem::new("Open dashboard", true, None);
    let status = MenuItem::new("Show status", true, None);
    let separator = PredefinedMenuItem::separator();
    let mode_menu = Submenu::new("Mode", true);
    let mut mode_items = Vec::new();
    let mut mode_ids = HashMap::new();
    for mode in runtime::all_modes(cfg) {
        let label = format!(
            "{} {}{}",
            if mode.name == active.name {
                "●"
            } else {
                "○"
            },
            mode.label,
            if mode.auto { " · auto" } else { "" }
        );
        let item = MenuItem::new(label, true, None);
        mode_ids.insert(item.id().clone(), mode.name.clone());
        mode_items.push(item);
    }
    let off = MenuItem::new(
        format!("{} Off", if active.name == "off" { "●" } else { "○" }),
        true,
        None,
    );
    mode_ids.insert(off.id().clone(), "off".to_string());
    let off_separator = PredefinedMenuItem::separator();
    let quit = MenuItem::new("Quit background app", true, None);
    let mode_refs: Vec<&dyn IsMenuItem> = mode_items
        .iter()
        .map(|item| item as &dyn IsMenuItem)
        .collect();
    mode_menu
        .append_items(&mode_refs)
        .and_then(|_| mode_menu.append(&off_separator))
        .and_then(|_| mode_menu.append(&off))
        .context("cannot build mode menu")?;
    let separator_2 = PredefinedMenuItem::separator();
    let items: [&dyn IsMenuItem; 6] = [&open, &status, &separator, &mode_menu, &separator_2, &quit];
    menu.append_items(&items)
        .context("cannot build tray menu")?;
    Ok(BuiltMenu {
        menu,
        open_id: open.id().clone(),
        status_id: status.id().clone(),
        quit_id: quit.id().clone(),
        mode_ids,
    })
}

pub fn open_dashboard() {
    let Ok(executable) = std::env::current_exe() else {
        return;
    };

    #[cfg(windows)]
    {
        let _ = Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(&executable)
            .arg("tui")
            .env("RAMSTER_ATTACHED", "1")
            .spawn();
    }

    #[cfg(target_os = "linux")]
    {
        let terminals: [(&str, &[&str]); 6] = [
            ("x-terminal-emulator", &["-e"]),
            ("gnome-terminal", &["--"]),
            ("konsole", &["-e"]),
            ("alacritty", &["-e"]),
            ("kitty", &[]),
            ("xterm", &["-e"]),
        ];
        for (terminal, prefix) in terminals {
            let mut command = Command::new(terminal);
            command
                .args(prefix)
                .arg(&executable)
                .arg("tui")
                .env("RAMSTER_ATTACHED", "1");
            if command.spawn().is_ok() {
                return;
            }
        }
    }
}

pub fn show_status(cfg: &Config, active: &ModeDef) {
    let state = runtime::read_state(cfg);
    let text = match &state {
        Some(state) => format!(
            "Mode: {}\nRAM {:.0}% used, {} free\nAnalyzer score: {} ({})",
            state.mode_label,
            state.ram_used_percent,
            fmt_bytes(state.ram_free),
            state.score,
            state.verdict
        ),
        None => format!("Mode: {}\nBackground daemon is starting", active.label),
    };
    crate::notify::send("ramster status", &text);
}

fn tooltip(state: Option<&RuntimeState>, active: &ModeDef) -> String {
    match state {
        Some(state) => format!(
            "ramster · {} · {:.0}% RAM · score {}/100",
            state.mode_label, state.ram_used_percent, state.score
        ),
        None => format!("ramster · {} · memory guard", active.label),
    }
}

fn load_icon() -> Result<Icon> {
    let image = image::load_from_memory(include_bytes!("../assets/ramster.png"))
        .context("cannot decode tray icon")?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).context("invalid tray icon pixels")
}

pub fn pump() {
    pump_events();
}

pub fn wait() {
    std::thread::sleep(Duration::from_millis(100));
}

#[cfg(windows)]
pub fn detach_console() {
    unsafe {
        windows_sys::Win32::System::Console::FreeConsole();
    }
}

#[cfg(not(windows))]
pub fn detach_console() {}

#[cfg(windows)]
fn pump_events() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(not(windows))]
fn pump_events() {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Snapshot, Usage};

    #[test]
    fn embedded_logo_decodes() {
        let image = image::load_from_memory(include_bytes!("../assets/ramster.png"))
            .unwrap()
            .into_rgba8();
        assert_eq!(image.dimensions(), (256, 256));
        assert_eq!(image.as_raw().len(), 256 * 256 * 4);
    }

    #[test]
    fn tooltip_without_state_is_stable() {
        let cfg = Config::default();
        let mode = runtime::off_mode(&cfg);
        assert_eq!(tooltip(None, &mode), "ramster · Off · memory guard");
    }

    #[test]
    fn tooltip_reports_score() {
        let cfg = Config::default();
        let mode = runtime::off_mode(&cfg);
        let state = RuntimeState {
            mode_label: "Auto".to_string(),
            ram_used_percent: 25.0,
            score: 7,
            ..RuntimeState::default()
        };
        let text = tooltip(Some(&state), &mode);
        assert!(text.contains("Auto"), "{text}");
        assert!(text.contains("25% RAM"), "{text}");
        assert!(text.contains("7/100"), "{text}");
    }

    #[test]
    fn status_format_uses_snapshot_fields() {
        let snapshot = Snapshot {
            ram: Usage {
                free: 2 * 1024 * 1024 * 1024,
                total: 8 * 1024 * 1024 * 1024,
            },
            ..Snapshot::default()
        };
        assert!(snapshot.ram.used_percent() > 70.0);
    }
}
