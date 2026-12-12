use crate::config::Config;
use crate::model::Snapshot;
use crate::output::fmt_bytes;
use anyhow::{Context, Result};
use std::process::Command;
use std::time::{Duration, Instant};
use tray_icon::menu::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder};

const TOOLTIP_REFRESH: Duration = Duration::from_secs(2);

pub fn run(cfg: &Config) -> Result<()> {
    let menu = Menu::new();
    let open = MenuItem::new("Open dashboard", true, None);
    let status = MenuItem::new("Show status", true, None);
    let separator = PredefinedMenuItem::separator();
    let quit = MenuItem::new("Quit", true, None);
    let items: [&dyn IsMenuItem; 4] = [&open, &status, &separator, &quit];
    menu.append_items(&items)
        .context("cannot build tray menu")?;

    let open_id = open.id().clone();
    let status_id = status.id().clone();
    let quit_id = quit.id().clone();

    let icon = load_icon()?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_icon(icon)
        .with_tooltip(tooltip(crate::sys::snapshot(cfg).ok().as_ref()))
        .with_menu_on_left_click(true)
        .build()
        .context("cannot create system tray icon")?;

    #[cfg(windows)]
    detach_console();

    let mut last_refresh = Instant::now();
    loop {
        pump_events();

        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == open_id {
                open_dashboard();
            } else if event.id == status_id {
                show_status(cfg);
            } else if event.id == quit_id {
                return Ok(());
            }
        }

        if last_refresh.elapsed() >= TOOLTIP_REFRESH {
            last_refresh = Instant::now();
            let snapshot = crate::sys::snapshot(cfg).ok();
            let _ = tray.set_tooltip(Some(tooltip(snapshot.as_ref())));
        }

        std::thread::sleep(Duration::from_millis(100));
    }
}

fn tooltip(snapshot: Option<&Snapshot>) -> String {
    match snapshot {
        Some(snapshot) => format!(
            "ramster · {:.0}% RAM used · {} free",
            snapshot.ram.used_percent(),
            fmt_bytes(snapshot.ram.free)
        ),
        None => "ramster · memory guard".to_string(),
    }
}

fn load_icon() -> Result<Icon> {
    let image = image::load_from_memory(include_bytes!("../assets/ramster.png"))
        .context("cannot decode tray icon")?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).context("invalid tray icon pixels")
}

fn show_status(cfg: &Config) {
    let text = match crate::sys::snapshot(cfg) {
        Ok(snapshot) => format!(
            "RAM {:.0}% used, {} free\nCompression: {}",
            snapshot.ram.used_percent(),
            fmt_bytes(snapshot.ram.free),
            snapshot.compression.detail
        ),
        Err(error) => format!("status unavailable: {error}"),
    };
    crate::notify::send("ramster status", &text);
}

fn open_dashboard() {
    let Ok(executable) = std::env::current_exe() else {
        return;
    };

    #[cfg(windows)]
    {
        let _ = Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(&executable)
            .arg("tui")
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
            command.args(prefix).arg(&executable).arg("tui");
            if command.spawn().is_ok() {
                return;
            }
        }
    }
}

#[cfg(windows)]
fn detach_console() {
    unsafe {
        windows_sys::Win32::System::Console::FreeConsole();
    }
}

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
    use super::tooltip;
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
    fn tooltip_without_snapshot_is_stable() {
        assert_eq!(tooltip(None), "ramster · memory guard");
    }

    #[test]
    fn tooltip_reports_free_memory() {
        let snapshot = Snapshot {
            ram: Usage {
                free: 2 * 1024 * 1024 * 1024,
                total: 8 * 1024 * 1024 * 1024,
            },
            ..Snapshot::default()
        };
        let text = tooltip(Some(&snapshot));
        assert!(text.contains("75% RAM used"), "{text}");
        assert!(text.contains("2.00 GiB free"), "{text}");
    }
}
