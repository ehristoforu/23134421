use crate::config::Config;
use crate::history::FrozenStore;
use crate::model::{CleanOptions, CompressOptions, FrozenEntry, KillSignal, ProcInfo};
use crate::output::fmt_bytes;
use crate::policy;
use crate::sys;

#[derive(Debug, Clone)]
pub enum Action {
    TrimIdle,
    Clean,
    ThawAll,
    EnableCompression,
    DisableCompression,
    Freeze(ProcInfo),
    Thaw(ProcInfo),
    Kill(ProcInfo),
}

#[derive(Debug)]
pub struct Outcome {
    pub message: String,
    pub ok: bool,
}

impl Action {
    pub fn label(&self) -> String {
        match self {
            Action::TrimIdle => "trim idle apps".to_string(),
            Action::Clean => "clean memory".to_string(),
            Action::ThawAll => "thaw all".to_string(),
            Action::EnableCompression => "enable compression".to_string(),
            Action::DisableCompression => "disable compression".to_string(),
            Action::Freeze(proc) => format!("freeze {}", proc.display_name()),
            Action::Thaw(proc) => format!("thaw {}", proc.display_name()),
            Action::Kill(proc) => format!("kill {}", proc.display_name()),
        }
    }

    pub fn destructive(&self) -> bool {
        matches!(self, Action::Kill(_))
    }

    pub fn confirm(&self) -> Option<(String, String)> {
        match self {
            Action::Kill(proc) => Some((
                "Kill process".to_string(),
                format!(
                    "Terminate {} (pid {})? The process gets a graceful close, then a forced stop if it does not exit.",
                    proc.display_name(),
                    proc.pid
                ),
            )),
            Action::Clean => Some((
                "Clean memory".to_string(),
                "Drop caches and compact memory on Linux, or empty idle working sets on Windows."
                    .to_string(),
            )),
            Action::EnableCompression => Some((
                "Enable compression".to_string(),
                "Enable zram/zswap on Linux or Windows Memory Compression.".to_string(),
            )),
            Action::DisableCompression => Some((
                "Disable compression".to_string(),
                "Disable only compression managed by ramster.".to_string(),
            )),
            _ => None,
        }
    }
}

pub fn perform(cfg: Config, action: Action) -> Outcome {
    match action {
        Action::TrimIdle => trim_idle(&cfg),
        Action::Clean => clean(&cfg),
        Action::ThawAll => thaw_all(&cfg),
        Action::EnableCompression => enable_compression(&cfg),
        Action::DisableCompression => disable_compression(&cfg),
        Action::Freeze(proc) => freeze(&cfg, &proc),
        Action::Thaw(proc) => thaw(&cfg, &proc),
        Action::Kill(proc) => kill(&cfg, &proc),
    }
}

fn trim_idle(cfg: &Config) -> Outcome {
    let protect = match policy::protect_matcher(cfg) {
        Ok(matcher) => matcher,
        Err(error) => return fail(format!("protect matcher: {error}")),
    };
    let processes = match sys::processes() {
        Ok(processes) => processes,
        Err(error) => return fail(format!("cannot list processes: {error}")),
    };
    let candidates = policy::trim_candidates(cfg, &processes, &protect);
    let mut done = 0usize;
    let mut freed = 0u64;
    let mut last_error = None;
    for proc in candidates.into_iter().take(8) {
        let target = (proc.rss / 4).max(1);
        match sys::trim(&proc, target, false) {
            Ok(report) => {
                done += 1;
                freed = freed.saturating_add(report.freed_bytes.unwrap_or(0));
            }
            Err(error) => last_error = Some(error.to_string()),
        }
    }
    if done == 0 {
        fail(last_error.unwrap_or_else(|| "no idle apps to trim".to_string()))
    } else {
        ok(format!(
            "trimmed {done} apps, reclaimed {}",
            fmt_bytes(freed)
        ))
    }
}

fn clean(cfg: &Config) -> Outcome {
    let _ = cfg;
    let options = CleanOptions {
        caches: cfg!(target_os = "linux"),
        working_sets: cfg!(windows),
        yes: true,
        ..CleanOptions::default()
    };
    match sys::clean(&options) {
        Ok(report) => ok(report.operations.join("; ")),
        Err(error) => fail(format!("clean failed: {error}")),
    }
}

fn thaw_all(cfg: &Config) -> Outcome {
    let mut store = match FrozenStore::load(cfg) {
        Ok(store) => store,
        Err(error) => return fail(format!("cannot load frozen state: {error}")),
    };
    let entries = store.entries().to_vec();
    if entries.is_empty() {
        return ok("nothing frozen");
    }
    let mut count = 0usize;
    let mut failed = 0usize;
    for entry in entries {
        if sys::thaw_entry(&entry).is_ok() {
            store.remove(&entry.key);
            count += 1;
        } else {
            failed += 1;
        }
    }
    if failed == 0 {
        ok(format!("thawed {count} apps"))
    } else {
        fail(format!("thawed {count}, failed {failed}"))
    }
}

fn enable_compression(cfg: &Config) -> Outcome {
    let options = CompressOptions {
        backend: cfg.compression.backend,
        algo: cfg.compression.algo.clone(),
        size: format!("{}%", cfg.compression.size_percent),
        max_pool_percent: cfg.compression.max_pool_percent,
        persist: false,
        yes: true,
    };
    match sys::compression_enable(cfg, &options) {
        Ok(state) => ok(format!(
            "compression {}: {}",
            state.backend.as_deref().unwrap_or("none"),
            state.detail
        )),
        Err(error) => fail(format!("compression failed: {error}")),
    }
}

fn disable_compression(cfg: &Config) -> Outcome {
    match sys::compression_disable(cfg) {
        Ok(state) => ok(format!("compression: {}", state.detail)),
        Err(error) => fail(format!("compression failed: {error}")),
    }
}

fn freeze(cfg: &Config, proc: &ProcInfo) -> Outcome {
    let handle = match sys::freeze(proc, true) {
        Ok(handle) => handle,
        Err(error) => return fail(format!("freeze failed: {error}")),
    };
    let _ = sys::reclaim_after_freeze(&handle, proc.rss / 2);
    let now = policy::now_ms();
    let (pid, start_time, cgroup) = handle.snapshot();
    let entry = FrozenEntry {
        key: handle.key(),
        pid,
        start_time,
        cgroup,
        name: handle.name().to_string(),
        frozen_at_ms: now,
        deadline_ms: Some(now.saturating_add(cfg.actions.freeze_hold_secs as i64 * 1000)),
    };
    let mut store = match FrozenStore::load(cfg) {
        Ok(store) => store,
        Err(error) => return fail(format!("cannot load frozen state: {error}")),
    };
    if let Err(error) = store.add(entry.clone()) {
        let _ = sys::thaw_entry(&entry);
        return fail(format!("cannot save frozen state: {error}"));
    }
    ok(format!("froze {} ({})", proc.display_name(), entry.key))
}

fn thaw(cfg: &Config, proc: &ProcInfo) -> Outcome {
    let mut store = match FrozenStore::load(cfg) {
        Ok(store) => store,
        Err(error) => return fail(format!("cannot load frozen state: {error}")),
    };
    let entry = store
        .entries()
        .iter()
        .find(|entry| {
            entry.pid == Some(proc.pid)
                || (entry.name.eq_ignore_ascii_case(&proc.name)
                    && entry.start_time == Some(proc.start_time))
        })
        .cloned()
        .unwrap_or_else(|| FrozenEntry {
            key: policy::freeze_key(proc),
            pid: Some(proc.pid),
            start_time: Some(proc.start_time),
            cgroup: proc.cgroup.clone(),
            name: proc.display_name(),
            frozen_at_ms: 0,
            deadline_ms: None,
        });
    match sys::thaw_entry(&entry) {
        Ok(()) => {
            store.remove(&entry.key);
            ok(format!("thawed {}", proc.display_name()))
        }
        Err(error) => fail(format!("thaw failed: {error}")),
    }
}

fn kill(cfg: &Config, proc: &ProcInfo) -> Outcome {
    match sys::kill_process(proc, KillSignal::Term, true, cfg.actions.sigterm_wait_ms) {
        Ok(report) => {
            let freed = report.freed_bytes.unwrap_or(proc.rss);
            ok(format!(
                "killed {} (pid {}), freed {}",
                proc.display_name(),
                proc.pid,
                fmt_bytes(freed)
            ))
        }
        Err(error) => fail(format!("kill failed: {error}")),
    }
}

fn ok(message: impl Into<String>) -> Outcome {
    Outcome {
        message: message.into(),
        ok: true,
    }
}

fn fail(message: impl Into<String>) -> Outcome {
    Outcome {
        message: message.into(),
        ok: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc() -> ProcInfo {
        ProcInfo {
            pid: 42,
            ppid: None,
            name: "firefox".to_string(),
            exe: Some("/usr/lib/firefox/firefox".to_string()),
            cmdline: "firefox --type=renderer".to_string(),
            user: None,
            rss: 1024,
            virtual_mem: 2048,
            cpu_usage: 1.0,
            start_time: 7,
            oom_score: Some(10),
            cgroup: Some("/app".to_string()),
            status: "Run".to_string(),
        }
    }

    #[test]
    fn labels_name_the_target() {
        let action = Action::Freeze(proc());
        assert!(action.label().contains("firefox"));
        assert!(!action.destructive());
        assert!(action.confirm().is_none());
    }

    #[test]
    fn kill_is_destructive_and_confirmed() {
        let action = Action::Kill(proc());
        assert!(action.destructive());
        let (title, body) = action.confirm().unwrap();
        assert_eq!(title, "Kill process");
        assert!(body.contains("42"));
    }

    #[test]
    fn system_actions_require_confirmation() {
        assert!(Action::Clean.confirm().is_some());
        assert!(Action::EnableCompression.confirm().is_some());
        assert!(Action::DisableCompression.confirm().is_some());
        assert!(Action::TrimIdle.confirm().is_none());
        assert!(Action::ThawAll.confirm().is_none());
    }
}
