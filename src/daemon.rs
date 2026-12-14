use crate::analyze;
use crate::config::Config;
use crate::engine::Engine;
use crate::runtime::{self, ModeDef, RuntimeState};
use crate::sys;
use crate::tray::{self, Tray, TrayEvent};
use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

const LOOP_DELAY: Duration = Duration::from_millis(100);
const CONFIG_RELOAD: Duration = Duration::from_secs(5);
const SPAWN_TIMEOUT: Duration = Duration::from_secs(3);

pub fn ensure(cfg: &Config, config_path: &Option<PathBuf>, system: bool) -> Result<()> {
    if let Some(state) = runtime::read_state(cfg) {
        if state.running && state.pid != 0 && pid_alive(state.pid) {
            return Ok(());
        }
    }

    let executable = std::env::current_exe().context("cannot locate ramster executable")?;
    let mut command = Command::new(executable);
    if let Some(path) = config_path {
        command.arg("--config").arg(path);
    }
    if system {
        command.arg("--system");
    }
    command
        .arg("__daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut command);

    let mut child = command.spawn().context("cannot start background daemon")?;
    let deadline = Instant::now() + SPAWN_TIMEOUT;
    while Instant::now() < deadline {
        if let Some(state) = runtime::read_state(cfg) {
            if state.pid == child.id() && pid_alive(state.pid) {
                return Ok(());
            }
        }
        if let Some(status) = child
            .try_wait()
            .context("cannot inspect background daemon")?
        {
            anyhow::bail!("background daemon exited during startup ({status})");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if pid_alive(child.id()) {
        Ok(())
    } else {
        anyhow::bail!("background daemon did not start")
    }
}

pub fn run(mut cfg: Config, config_path: Option<PathBuf>, system: bool) -> Result<()> {
    let self_pid = std::process::id();
    if let Some(state) = runtime::read_state(&cfg) {
        if state.running && state.pid != 0 && state.pid != self_pid && pid_alive(state.pid) {
            anyhow::bail!("background daemon is already running (pid {})", state.pid);
        }
    }

    tray::detach_console();
    let mut mode = runtime::active_mode(&cfg);
    write_initial(&cfg, &mode)?;
    let _ = runtime::append_event_for(&cfg, "daemon", "background daemon started");

    let mut tray_icon = match Tray::new(&cfg, &mode, runtime::read_state(&cfg).as_ref()) {
        Ok(tray) => Some(tray),
        Err(error) => {
            let _ =
                runtime::append_event_for(&cfg, "tray", &format!("tray unavailable: {error:#}"));
            None
        }
    };

    let watched_config = config_path
        .clone()
        .unwrap_or_else(|| Config::default_path(system));
    let mut last_config_mtime = file_mtime(&watched_config);
    let mut engine: Option<Engine> = None;
    let mut engine_key = String::new();
    let mut first_engine = true;
    let mut last_sample = Instant::now()
        .checked_sub(Duration::from_secs(3600))
        .unwrap_or_else(Instant::now);
    let mut last_config = Instant::now();
    let mut last_verdict = String::new();

    loop {
        if last_config.elapsed() >= CONFIG_RELOAD {
            last_config = Instant::now();
            let mtime = file_mtime(&watched_config);
            if mtime != last_config_mtime {
                last_config_mtime = mtime;
                match Config::load(config_path.clone(), system) {
                    Ok(fresh) => {
                        cfg = fresh;
                        engine = None;
                        engine_key.clear();
                    }
                    Err(error) => {
                        let _ = runtime::append_event_for(
                            &cfg,
                            "config",
                            &format!("reload failed: {error}"),
                        );
                    }
                }
            }
        }

        let active = runtime::active_mode(&cfg);
        if mode_signature(&active) != mode_signature(&mode) {
            mode = active;
            engine = None;
            engine_key.clear();
            let _ = runtime::append_event_for(
                &cfg,
                "mode",
                &format!("active mode: {} ({})", mode.label, mode.name),
            );
            if let Some(tray_icon) = tray_icon.as_mut() {
                if let Err(error) = tray_icon.rebuild(&cfg, &mode) {
                    let _ = runtime::append_event_for(
                        &cfg,
                        "tray",
                        &format!("cannot refresh tray menu: {error:#}"),
                    );
                }
            }
        }

        if let Some(tray_icon) = tray_icon.as_mut() {
            for event in tray_icon.poll() {
                match event {
                    TrayEvent::Open => tray::open_dashboard(),
                    TrayEvent::Status => tray::show_status(&cfg, &mode),
                    TrayEvent::Mode(name) => {
                        if let Err(error) = runtime::set_mode(&cfg, &name) {
                            let _ = runtime::append_event_for(
                                &cfg,
                                "mode",
                                &format!("cannot set mode {name}: {error}"),
                            );
                        }
                    }
                    TrayEvent::Quit => {
                        let _ =
                            runtime::append_event_for(&cfg, "daemon", "background daemon stopped");
                        let mut state = runtime::read_state(&cfg).unwrap_or_default();
                        state.running = false;
                        state.updated_ms = crate::policy::now_ms();
                        let _ = runtime::write_state(&cfg, &state);
                        return Ok(());
                    }
                }
            }
        } else {
            tray::pump();
        }

        let interval = Duration::from_millis(cfg.general.interval_ms.clamp(250, 60_000));
        if last_sample.elapsed() >= interval {
            last_sample = Instant::now();
            let mut effective = cfg.clone();
            runtime::apply_to_config(&mode, &mut effective);
            let key = mode_signature(&mode);
            if mode.auto && engine_key != key {
                let built = if first_engine {
                    Engine::new(effective.clone(), cfg.general.dry_run)
                } else {
                    Engine::attached(effective.clone(), cfg.general.dry_run)
                };
                match built {
                    Ok(fresh) => {
                        engine = Some(fresh);
                        engine_key = key;
                        first_engine = false;
                    }
                    Err(error) => {
                        engine = None;
                        let _ = runtime::append_event_for(
                            &cfg,
                            "engine",
                            &format!("cannot start action engine: {error:#}"),
                        );
                    }
                }
            }

            let snapshot = match sys::snapshot(&cfg) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    let _ = runtime::append_event_for(
                        &cfg,
                        "sample",
                        &format!("snapshot failed: {error}"),
                    );
                    tray::wait();
                    continue;
                }
            };
            let processes = sys::processes().unwrap_or_default();
            let analysis = analyze::analyze(&cfg, &mode, &snapshot, &processes);

            let mut actions = Vec::new();
            if mode.auto {
                if let Some(engine) = engine.as_mut() {
                    match engine.tick() {
                        Ok(report) => actions = report.actions,
                        Err(error) => {
                            let _ = runtime::append_event_for(
                                &cfg,
                                "engine",
                                &format!("action cycle failed: {error:#}"),
                            );
                        }
                    }
                }
            }

            let frozen = crate::history::FrozenStore::load(&cfg)
                .map(|store| store.entries().len())
                .unwrap_or(0);
            let state = runtime::snapshot_state(
                &mode,
                &snapshot,
                analysis.score,
                analysis.verdict,
                analysis.recommendations.clone(),
                analysis.risks.clone(),
                frozen,
            );
            let _ = runtime::write_state(&cfg, &state);
            if let Some(tray_icon) = tray_icon.as_mut() {
                tray_icon.update_tooltip(Some(&state), &mode);
            }
            let verdict = state.verdict.clone();
            if verdict != last_verdict {
                last_verdict = verdict;
                let message = format!(
                    "{} score {} · {}",
                    mode.label,
                    state.score,
                    state
                        .recommendations
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "memory stable".to_string())
                );
                let _ = runtime::append_event_for(&cfg, "analysis", &message);
            }
            for action in actions {
                let _ = runtime::append_event_for(&cfg, "action", &action);
            }
        }

        tray::wait();
    }
}

fn mode_signature(mode: &ModeDef) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        mode.name,
        mode.auto,
        mode.sensitivity,
        mode.ram_warn,
        mode.ram_kill,
        mode.psi_warn,
        mode.psi_kill
    )
}

fn file_mtime(path: &std::path::Path) -> Option<SystemTime> {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
}

fn write_initial(cfg: &Config, mode: &ModeDef) -> Result<()> {
    let state = RuntimeState {
        pid: std::process::id(),
        running: true,
        mode: mode.name.clone(),
        mode_label: mode.label.clone(),
        auto: mode.auto,
        score: 0,
        verdict: "starting".to_string(),
        recommendations: vec!["background daemon is sampling memory".to_string()],
        updated_ms: crate::policy::now_ms(),
        ..RuntimeState::default()
    };
    runtime::write_state(cfg, &state)
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(pid as i32, 0) };
        if result == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        sys::process_by_pid(pid).ok().flatten().is_some()
    }
}

fn detach(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0000_0008 | 0x0800_0000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_is_alive() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
    }

    #[test]
    fn initial_state_marks_daemon_running() {
        let cfg = Config::default();
        let mode = runtime::off_mode(&cfg);
        let state = RuntimeState {
            pid: 42,
            running: true,
            mode: mode.name.clone(),
            ..RuntimeState::default()
        };
        assert!(state.running);
        assert_eq!(state.mode, "off");
    }
}
