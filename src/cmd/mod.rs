pub mod act;
pub mod guard;
pub mod manage;
pub mod observe;

use crate::cli::SignalArg;
use crate::config::Config;
use crate::model::{KillSignal, ProcInfo};

pub fn parse_signal(value: SignalArg) -> KillSignal {
    match value {
        SignalArg::Term => KillSignal::Term,
        SignalArg::Kill => KillSignal::Kill,
    }
}

pub fn resolve_selector(
    cfg: &Config,
    procs: &[ProcInfo],
    target: Option<&str>,
    app: Option<&str>,
    pid: Option<u32>,
    idle: bool,
) -> Vec<ProcInfo> {
    if let Some(pid) = pid {
        return procs.iter().filter(|p| p.pid == pid).cloned().collect();
    }
    if let Some(app) = app {
        return match_app(procs, app);
    }
    if let Some(target) = target {
        if let Ok(pid) = target.parse::<u32>() {
            return procs.iter().filter(|p| p.pid == pid).cloned().collect();
        }
        return match_app(procs, target);
    }
    if idle {
        return procs.iter().filter(|p| is_idle(p, cfg)).cloned().collect();
    }
    Vec::new()
}

pub fn match_app(procs: &[ProcInfo], needle: &str) -> Vec<ProcInfo> {
    let lower = needle.to_ascii_lowercase();
    let exact: Vec<ProcInfo> = procs
        .iter()
        .filter(|p| {
            p.name.eq_ignore_ascii_case(needle)
                || p.exe_name()
                    .map(|name| name.eq_ignore_ascii_case(needle))
                    .unwrap_or(false)
        })
        .cloned()
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    procs
        .iter()
        .filter(|p| {
            p.name.to_ascii_lowercase().contains(&lower)
                || p.exe
                    .as_deref()
                    .map(|v| v.to_ascii_lowercase().contains(&lower))
                    .unwrap_or(false)
        })
        .cloned()
        .collect()
}

pub fn is_idle(proc: &ProcInfo, cfg: &Config) -> bool {
    proc.cpu_usage < 2.0 && proc.rss >= cfg.actions.min_rss_bytes
}

pub fn app_group_key(proc: &ProcInfo) -> String {
    if let Some(cgroup) = &proc.cgroup {
        return format!("cg:{cgroup}");
    }
    if let Some(exe) = &proc.exe {
        return format!("exe:{exe}");
    }
    format!("name:{}", proc.name)
}

pub fn dedup_by_group(procs: Vec<ProcInfo>) -> Vec<ProcInfo> {
    let mut seen = std::collections::HashSet::new();
    procs
        .into_iter()
        .filter(|p| seen.insert(app_group_key(p)))
        .collect()
}
