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

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(name: &str, pid: u32, rss: u64, cpu: f32) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: None,
            name: name.to_string(),
            exe: Some(format!("/usr/bin/{name}")),
            cmdline: format!("/usr/bin/{name}"),
            user: None,
            rss,
            virtual_mem: 0,
            cpu_usage: cpu,
            start_time: 1,
            oom_score: None,
            cgroup: Some(format!("/app/{name}")),
            status: "Run".to_string(),
        }
    }

    #[test]
    fn signal_mapping_is_exhaustive() {
        assert_eq!(parse_signal(SignalArg::Term), KillSignal::Term);
        assert_eq!(parse_signal(SignalArg::Kill), KillSignal::Kill);
    }

    #[test]
    fn selectors_prefer_pid_then_name_then_idle() {
        let mut cfg = Config::default();
        cfg.actions.min_rss_bytes = 100;
        let procs = vec![
            proc("firefox", 10, 200, 0.0),
            proc("firefox", 11, 300, 50.0),
            proc("sleepy", 12, 400, 0.5),
        ];
        let by_pid = resolve_selector(&cfg, &procs, None, None, Some(12), false);
        assert_eq!(by_pid.len(), 1);
        let by_target = resolve_selector(&cfg, &procs, Some("firefox"), None, None, false);
        assert_eq!(by_target.len(), 2);
        let by_idle = resolve_selector(&cfg, &procs, None, None, None, true);
        let pids: Vec<u32> = by_idle.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![10, 12]);
        assert!(resolve_selector(&cfg, &procs, None, None, None, false).is_empty());
        assert!(
            resolve_selector(&cfg, &procs, None, Some("firefox"), Some(12), false)[0].pid == 12
        );
    }

    #[test]
    fn app_matching_prefers_exact_names() {
        let procs = vec![
            proc("firefox", 20, 10, 0.0),
            proc("firefox-esr", 21, 10, 0.0),
            proc("other", 22, 10, 0.0),
        ];
        let exact = match_app(&procs, "FIREFOX");
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].pid, 20);
        let partial = match_app(&procs, "fire");
        assert_eq!(partial.len(), 2);
        assert!(match_app(&procs, "absent").is_empty());
    }

    #[test]
    fn idle_requires_low_cpu_and_minimum_rss() {
        let mut cfg = Config::default();
        cfg.actions.min_rss_bytes = 100;
        assert!(is_idle(&proc("a", 1, 100, 0.0), &cfg));
        assert!(!is_idle(&proc("a", 1, 99, 0.0), &cfg));
        assert!(!is_idle(&proc("a", 1, 100, 5.0), &cfg));
    }

    #[test]
    fn grouping_prefers_cgroup_and_deduplicates() {
        let mut first = proc("app", 30, 10, 0.0);
        first.cgroup = Some("/app".to_string());
        let mut second = proc("app", 31, 10, 0.0);
        second.cgroup = Some("/app".to_string());
        let third = proc("app", 32, 10, 0.0);
        let result = dedup_by_group(vec![first, second, third]);
        assert_eq!(result.len(), 2);
        assert_eq!(app_group_key(&result[0]), "cg:/app");
    }
}
