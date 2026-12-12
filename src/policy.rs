use crate::config::Config;
use crate::model::{Breach, Metric, ProcInfo, Snapshot, Unit, Usage, Verdict};
use crate::sys;
use regex::Regex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub enum Pattern {
    Regex(Regex),
    Prefix(String),
    Substring(String),
    Scoped(Regex, Box<Pattern>),
}

#[derive(Debug, Clone, Default)]
pub struct Matcher {
    patterns: Vec<Pattern>,
}

impl Matcher {
    pub fn new(patterns: &[String]) -> Result<Self, regex::Error> {
        let mut compiled = Vec::with_capacity(patterns.len());
        for pattern in patterns {
            compiled.push(compile_pattern(pattern)?);
        }
        Ok(Self { patterns: compiled })
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn matches(&self, proc: &ProcInfo) -> bool {
        self.patterns
            .iter()
            .any(|pattern| match_pattern(pattern, proc))
    }

    pub fn match_index(&self, proc: &ProcInfo) -> Option<usize> {
        self.patterns
            .iter()
            .position(|pattern| match_pattern(pattern, proc))
    }
}

fn compile_pattern(pattern: &str) -> Result<Pattern, regex::Error> {
    if let Some(rest) = pattern.strip_prefix("@[") {
        if let Some(end) = rest.find("]@") {
            let cgroup = &rest[..end];
            let proc_part = rest[end + 2..].trim();
            return Ok(Pattern::Scoped(
                Regex::new(cgroup)?,
                Box::new(compile_pattern(proc_part)?),
            ));
        }
    }
    if pattern.len() >= 2 && pattern.starts_with('/') && pattern.ends_with('/') {
        return Ok(Pattern::Regex(Regex::new(&pattern[1..pattern.len() - 1])?));
    }
    if let Some(prefix) = pattern.strip_prefix('^') {
        return Ok(Pattern::Prefix(prefix.to_string()));
    }
    Ok(Pattern::Substring(pattern.to_string()))
}

fn text_fields(proc: &ProcInfo) -> [&str; 3] {
    [
        proc.name.as_str(),
        proc.exe.as_deref().unwrap_or(""),
        proc.cmdline.as_str(),
    ]
}

fn match_pattern(pattern: &Pattern, proc: &ProcInfo) -> bool {
    match pattern {
        Pattern::Regex(re) => text_fields(proc).iter().any(|field| re.is_match(field)),
        Pattern::Prefix(prefix) => {
            proc.exe.as_deref().unwrap_or("").starts_with(prefix)
                || proc.cmdline.starts_with(prefix)
        }
        Pattern::Substring(needle) => {
            let needle = needle.to_ascii_lowercase();
            text_fields(proc)
                .iter()
                .any(|field| field.to_ascii_lowercase().contains(&needle))
        }
        Pattern::Scoped(cgroup_re, inner) => {
            let Some(cgroup) = proc.cgroup.as_deref() else {
                return false;
            };
            cgroup_re.is_match(cgroup) && match_pattern(inner, proc)
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PolicyState {
    pub last_warn_ms: i64,
    pub last_action_ms: i64,
    pub last_kill_ms: i64,
    pub psi_warn_latched: bool,
    pub psi_kill_latched: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum Decision {
    Normal,
    Warn(Breach),
    Critical(Breach),
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn evaluate(cfg: &Config, snap: &Snapshot, state: &mut PolicyState, now: i64) -> Decision {
    update_psi_latches(cfg, snap, state, now);

    if let Some(breach) = ram_kill_breach(cfg, snap) {
        if swap_gates_met(cfg, snap) {
            return Decision::Critical(breach);
        }
    }
    if let Some(breach) = psi_kill_breach(cfg, snap, state) {
        return Decision::Critical(breach);
    }
    if let Some(breach) = commit_kill_breach(cfg, snap) {
        return Decision::Critical(breach);
    }

    if let Some(breach) = ram_warn_breach(cfg, snap) {
        if now - state.last_warn_ms >= 30_000 {
            state.last_warn_ms = now;
            return Decision::Warn(breach);
        }
    }
    if let Some(breach) = psi_warn_breach(cfg, snap, state) {
        state.psi_warn_latched = true;
        if now - state.last_warn_ms >= 30_000 {
            state.last_warn_ms = now;
            return Decision::Warn(breach);
        }
    }
    Decision::Normal
}

pub fn is_critical(cfg: &Config, snap: &Snapshot) -> Option<Breach> {
    if let Some(breach) = ram_kill_breach(cfg, snap) {
        if swap_gates_met(cfg, snap) {
            return Some(breach);
        }
    }
    if let Some(breach) = psi_kill_breach(cfg, snap, &PolicyState::default()) {
        return Some(breach);
    }
    commit_kill_breach(cfg, snap)
}

fn update_psi_latches(cfg: &Config, snap: &Snapshot, state: &mut PolicyState, now: i64) {
    let Some(psi) = snap.psi else {
        return;
    };
    let warn_pressure = psi.value(cfg.psi.warn_signal);
    let kill_pressure = psi.value(cfg.psi.kill_signal);
    if state.psi_warn_latched && warn_pressure < cfg.psi.warn_reset_percent {
        state.psi_warn_latched = false;
    }
    if state.psi_kill_latched {
        let cooled = now - state.last_kill_ms >= cfg.psi.kill_cooldown_ms as i64;
        if kill_pressure < cfg.psi.kill_reset_percent || cooled {
            state.psi_kill_latched = false;
        }
    }
}

fn ram_kill_breach(cfg: &Config, snap: &Snapshot) -> Option<Breach> {
    crossed(
        Metric::Ram,
        cfg.ram.kill_min_free_percent,
        cfg.ram.kill_min_free_bytes.as_deref(),
        snap.ram,
    )
}

fn ram_warn_breach(cfg: &Config, snap: &Snapshot) -> Option<Breach> {
    crossed(
        Metric::Ram,
        cfg.ram.warn_min_free_percent,
        cfg.ram.warn_min_free_bytes.as_deref(),
        snap.ram,
    )
}

fn psi_kill_breach(cfg: &Config, snap: &Snapshot, state: &PolicyState) -> Option<Breach> {
    if !cfg.psi.enabled || state.psi_kill_latched {
        return None;
    }
    let psi = snap.psi?;
    let pressure = psi.value(cfg.psi.kill_signal);
    (pressure > cfg.psi.kill_max_percent).then_some(Breach {
        metric: Metric::Psi,
        observed: pressure,
        threshold: cfg.psi.kill_max_percent,
        unit: Unit::Percent,
        signal: Some(cfg.psi.kill_signal),
    })
}

fn psi_warn_breach(cfg: &Config, snap: &Snapshot, state: &PolicyState) -> Option<Breach> {
    if !cfg.psi.enabled || state.psi_warn_latched {
        return None;
    }
    let psi = snap.psi?;
    let pressure = psi.value(cfg.psi.warn_signal);
    (pressure > cfg.psi.warn_max_percent).then_some(Breach {
        metric: Metric::Psi,
        observed: pressure,
        threshold: cfg.psi.warn_max_percent,
        unit: Unit::Percent,
        signal: Some(cfg.psi.warn_signal),
    })
}

fn commit_kill_breach(cfg: &Config, snap: &Snapshot) -> Option<Breach> {
    let commit = snap.commit?;
    let used = commit.used_percent();
    (used >= cfg.ram.commit_kill_percent).then_some(Breach {
        metric: Metric::Commit,
        observed: used,
        threshold: cfg.ram.commit_kill_percent,
        unit: Unit::Percent,
        signal: None,
    })
}

fn crossed(metric: Metric, percent: f64, bytes: Option<&str>, usage: Usage) -> Option<Breach> {
    if let Some(raw) = bytes {
        let threshold = crate::config::parse_size(raw).ok()?;
        if usage.free < threshold {
            return Some(Breach {
                metric,
                observed: usage.free as f64,
                threshold: threshold as f64,
                unit: Unit::Bytes,
                signal: None,
            });
        }
        return None;
    }
    let free = usage.free_percent();
    (free < percent).then_some(Breach {
        metric,
        observed: free,
        threshold: percent,
        unit: Unit::Percent,
        signal: None,
    })
}

fn swap_gates_met(cfg: &Config, snap: &Snapshot) -> bool {
    let gates = [
        (
            cfg.swap.kill_min_free_percent,
            cfg.swap.kill_min_free_bytes.as_deref(),
            snap.swap,
        ),
        (
            cfg.zram.kill_min_free_percent,
            cfg.zram.kill_min_free_bytes.as_deref(),
            snap.zram,
        ),
    ];
    for (percent, bytes, usage) in gates {
        let Some(usage) = usage else {
            continue;
        };
        if usage.total == 0 {
            continue;
        }
        if crossed(Metric::Swap, percent, bytes, usage).is_none() {
            return false;
        }
    }
    true
}

pub fn target_bytes(cfg: &Config, snap: &Snapshot, breach: &Breach) -> u64 {
    match breach.metric {
        Metric::Ram => {
            let kill_level = threshold_bytes(
                cfg.ram.kill_min_free_percent,
                cfg.ram.kill_min_free_bytes.as_deref(),
                snap.ram.total,
            );
            let warn_level = threshold_bytes(
                cfg.ram.warn_min_free_percent,
                cfg.ram.warn_min_free_bytes.as_deref(),
                snap.ram.total,
            );
            let level = match cfg.actions.kill_until {
                crate::model::KillUntil::WarnThreshold => kill_level.max(warn_level),
                crate::model::KillUntil::KillThreshold => kill_level,
            };
            level.saturating_sub(snap.ram.free).max(1)
        }
        _ => crate::config::parse_size(&cfg.psi.amount_to_free).unwrap_or(1024 * 1024 * 1024),
    }
}

fn threshold_bytes(percent: f64, bytes: Option<&str>, total: u64) -> u64 {
    if let Some(raw) = bytes {
        crate::config::parse_size(raw).unwrap_or(0)
    } else {
        (total as f64 * percent / 100.0) as u64
    }
}

pub fn protect_matcher(cfg: &Config) -> Result<Matcher, regex::Error> {
    let mut patterns = cfg.actions.protect.clone();
    for name in sys::default_protected() {
        patterns.push((*name).to_string());
    }
    patterns.sort();
    patterns.dedup();
    Matcher::new(&patterns)
}

pub fn kill_matcher(cfg: &Config) -> Result<Matcher, regex::Error> {
    Matcher::new(&cfg.actions.kill_targets)
}

pub fn is_protected(protect: &Matcher, proc: &ProcInfo) -> bool {
    protect.matches(proc) || proc.name.eq_ignore_ascii_case("ramster")
}

pub fn is_bloat(cfg: &Config, proc: &ProcInfo) -> bool {
    let check = |name: &str| {
        sys::default_bloat()
            .iter()
            .copied()
            .chain(cfg.bloat.safe_to_kill.iter().map(|v| v.as_str()))
            .any(|item| item.eq_ignore_ascii_case(name))
    };
    check(&proc.name) || proc.exe_name().map(|name| check(name)).unwrap_or(false)
}

pub fn kill_candidates(
    cfg: &Config,
    procs: &[ProcInfo],
    protect: &Matcher,
    kill_targets: &Matcher,
    only_dangerous: bool,
    growth: &std::collections::HashMap<u32, f64>,
) -> Vec<ProcInfo> {
    let self_pid = std::process::id();
    let mut scored: Vec<(usize, i64, ProcInfo)> = Vec::new();
    for proc in procs {
        if proc.pid == self_pid || is_protected(protect, proc) {
            continue;
        }
        if proc.status.to_ascii_lowercase().contains("zombie") {
            continue;
        }
        let match_index = kill_targets.match_index(proc);
        if match_index.is_none() && !cfg.actions.allow_kill_outside_targets && !only_dangerous {
            continue;
        }
        let index = match_index.unwrap_or(usize::MAX / 2);
        let score = match cfg.actions.kill_strategy {
            crate::model::KillStrategy::OomScore => proc.oom_score.unwrap_or(0),
            crate::model::KillStrategy::Rss => proc.rss as i64,
        };
        let growth_score = growth
            .get(&proc.pid)
            .copied()
            .map(|v| (v * 4.0) as i64)
            .unwrap_or(0);
        let total = if only_dangerous {
            growth_score + proc.rss as i64
        } else {
            score
        };
        scored.push((index, total, proc.clone()));
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.rss.cmp(&a.2.rss))
    });
    scored.into_iter().map(|(_, _, proc)| proc).collect()
}

pub fn freeze_candidate(
    cfg: &Config,
    procs: &[ProcInfo],
    protect: &Matcher,
    frozen_keys: &std::collections::HashSet<String>,
) -> Option<ProcInfo> {
    let self_pid = std::process::id();
    let foreground = sys::foreground_pid();
    procs
        .iter()
        .filter(|proc| {
            proc.pid != self_pid
                && Some(proc.pid) != foreground
                && !is_protected(protect, proc)
                && proc.rss >= cfg.actions.min_rss_bytes
                && proc.cpu_usage < 2.0
                && !frozen_keys.contains(&freeze_key(proc))
                && !(cfg!(target_os = "linux") && proc.cgroup.is_none())
        })
        .max_by_key(|proc| proc.rss)
        .cloned()
}

pub fn trim_candidates(cfg: &Config, procs: &[ProcInfo], protect: &Matcher) -> Vec<ProcInfo> {
    let self_pid = std::process::id();
    let foreground = sys::foreground_pid();
    let mut out: Vec<ProcInfo> = procs
        .iter()
        .filter(|proc| {
            proc.pid != self_pid
                && Some(proc.pid) != foreground
                && !is_protected(protect, proc)
                && proc.rss >= cfg.actions.min_rss_bytes
                && proc.cpu_usage < 2.0
                && !(cfg!(target_os = "linux") && proc.cgroup.is_none())
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| b.rss.cmp(&a.rss));
    out.truncate(8);
    out
}

pub fn freeze_key(proc: &ProcInfo) -> String {
    if cfg!(target_os = "linux") {
        if let Some(cgroup) = &proc.cgroup {
            return format!("cg:{cgroup}");
        }
    }
    format!("pid:{}:{}", proc.pid, proc.start_time)
}

pub fn verdict_of(decision: Decision) -> Verdict {
    match decision {
        Decision::Normal => Verdict::Normal,
        Decision::Warn(_) => Verdict::Warn,
        Decision::Critical(_) => Verdict::Critical,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(name: &str) -> ProcInfo {
        ProcInfo {
            pid: 10,
            ppid: None,
            name: name.to_string(),
            exe: Some(format!("/usr/bin/{name}")),
            cmdline: format!("/usr/bin/{name}"),
            user: None,
            rss: 100,
            virtual_mem: 0,
            cpu_usage: 0.0,
            start_time: 1,
            oom_score: Some(10),
            cgroup: Some("/user.slice/app.slice".to_string()),
            status: "Run".to_string(),
        }
    }

    #[test]
    fn patterns_match() {
        let matcher = Matcher::new(&["/fire.*/".to_string()]).unwrap();
        assert!(matcher.matches(&proc("firefox")));
        let prefix = Matcher::new(&["^/usr/bin/fire".to_string()]).unwrap();
        assert!(prefix.matches(&proc("firefox")));
        let scoped = Matcher::new(&["@[/app.slice]@ firefox".to_string()]).unwrap();
        assert!(scoped.matches(&proc("firefox")));
    }
}

#[cfg(test)]
mod extended_tests {
    use super::*;
    use crate::model::{KillSignal, PsiReading, Usage};
    use std::collections::{HashMap, HashSet};

    fn proc(name: &str, pid: u32, rss: u64) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: None,
            name: name.to_string(),
            exe: Some(format!("/usr/bin/{name}")),
            cmdline: format!("/usr/bin/{name} --type=renderer"),
            user: None,
            rss,
            virtual_mem: rss,
            cpu_usage: 0.0,
            start_time: 100,
            oom_score: Some(rss as i64 / 1024),
            cgroup: Some(format!("/user.slice/{name}.slice")),
            status: "Run".to_string(),
        }
    }

    fn snap_ram(free: u64, total: u64) -> Snapshot {
        Snapshot {
            ram: Usage { free, total },
            ..Snapshot::default()
        }
    }

    fn healthy() -> Snapshot {
        Snapshot {
            ram: Usage {
                free: 6_000,
                total: 10_000,
            },
            psi: Some(PsiReading {
                some_avg10: 1.0,
                full_avg10: 0.5,
                ..PsiReading::default()
            }),
            ..Snapshot::default()
        }
    }

    #[test]
    fn ram_critical_requires_swap_gates() {
        let cfg = Config::default();
        let mut snap = snap_ram(50, 10_000);
        snap.swap = Some(Usage {
            free: 100,
            total: 1000,
        });
        assert!(ram_kill_breach(&cfg, &snap).is_some());
        assert!(!swap_gates_met(&cfg, &snap));
        assert!(is_critical(&cfg, &snap).is_none());

        snap.swap = Some(Usage {
            free: 1,
            total: 1000,
        });
        assert!(is_critical(&cfg, &snap).is_some());
    }

    #[test]
    fn no_swap_means_gate_is_open() {
        let cfg = Config::default();
        let snap = snap_ram(50, 10_000);
        assert!(is_critical(&cfg, &snap).is_some());
    }

    #[test]
    fn psi_kill_latches_and_cools_down() {
        let cfg = Config::default();
        let mut snap = healthy();
        snap.psi = Some(PsiReading {
            some_avg10: 95.0,
            ..PsiReading::default()
        });
        let mut state = PolicyState::default();
        assert!(matches!(
            evaluate(&cfg, &snap, &mut state, 1_000),
            Decision::Critical(_)
        ));
        state.psi_kill_latched = true;
        state.last_kill_ms = 1_000;
        assert!(!matches!(
            evaluate(&cfg, &snap, &mut state, 2_000),
            Decision::Critical(_)
        ));
        assert!(matches!(
            evaluate(
                &cfg,
                &snap,
                &mut state,
                1_000 + cfg.psi.kill_cooldown_ms as i64 + 1
            ),
            Decision::Critical(_)
        ));
    }

    #[test]
    fn psi_warn_resets_below_threshold() {
        let cfg = Config::default();
        let mut state = PolicyState {
            psi_warn_latched: true,
            ..PolicyState::default()
        };
        let mut snap = healthy();
        snap.psi = Some(PsiReading {
            some_avg10: cfg.psi.warn_reset_percent - 1.0,
            ..PsiReading::default()
        });
        update_psi_latches(&cfg, &snap, &mut state, 0);
        assert!(!state.psi_warn_latched);
    }

    #[test]
    fn warning_is_throttled() {
        let cfg = Config::default();
        let snap = snap_ram(1_200, 10_000);
        let mut state = PolicyState::default();
        assert!(matches!(
            evaluate(&cfg, &snap, &mut state, 100_000),
            Decision::Warn(_)
        ));
        assert!(matches!(
            evaluate(&cfg, &snap, &mut state, 110_000),
            Decision::Normal
        ));
        assert!(matches!(
            evaluate(&cfg, &snap, &mut state, 131_000),
            Decision::Warn(_)
        ));
    }

    #[test]
    fn commit_pressure_is_critical() {
        let cfg = Config::default();
        let mut snap = healthy();
        snap.commit = Some(Usage {
            free: 1,
            total: 100,
        });
        assert!(is_critical(&cfg, &snap).is_some());
    }

    #[test]
    fn target_bytes_uses_configured_threshold() {
        let mut cfg = Config::default();
        cfg.ram.kill_min_free_percent = 10.0;
        cfg.ram.warn_min_free_percent = 15.0;
        cfg.ram.kill_min_free_bytes = None;
        cfg.ram.warn_min_free_bytes = None;
        let snap = snap_ram(20, 1000);
        let breach = Breach {
            metric: Metric::Ram,
            observed: 20.0,
            threshold: 10.0,
            unit: Unit::Percent,
            signal: None,
        };
        assert_eq!(target_bytes(&cfg, &snap, &breach), 80);
        cfg.actions.kill_until = crate::model::KillUntil::WarnThreshold;
        assert_eq!(target_bytes(&cfg, &snap, &breach), 130);
    }

    #[test]
    fn protect_fails_closed_for_scoped_patterns() {
        let matcher = Matcher::new(&["@[/system.slice]@ systemd".to_string()]).unwrap();
        let mut proc = proc("systemd", 1, 100);
        proc.cgroup = None;
        assert!(!matcher.matches(&proc));
        proc.cgroup = Some("/system.slice".to_string());
        assert!(matcher.matches(&proc));
    }

    #[test]
    fn protected_names_include_self_guard() {
        let cfg = Config::default();
        let protect = protect_matcher(&cfg).unwrap();
        assert!(is_protected(&protect, &proc("ramster", 99, 1)));
        assert!(is_protected(&protect, &proc("lsass.exe", 5, 1)));
        assert!(!is_protected(&protect, &proc("firefox", 7, 1)));
    }

    #[test]
    fn kill_candidates_skip_protected_and_self() {
        let cfg = Config::default();
        let protect = protect_matcher(&cfg).unwrap();
        let targets = Matcher::new(&["firefox".to_string()]).unwrap();
        let mut protected = proc("firefox", 11, 500);
        protected.name = "systemd".to_string();
        let mut zombie = proc("firefox", 12, 500);
        zombie.status = "Zombie".to_string();
        let procs = vec![
            proc("firefox", 21, 100),
            proc("firefox", 22, 900),
            protected,
            zombie,
            proc("other", 23, 900),
        ];
        let out = kill_candidates(&cfg, &procs, &protect, &targets, false, &HashMap::new());
        let pids: Vec<u32> = out.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![22, 21]);
        assert!(!pids.contains(&std::process::id()));
    }

    #[test]
    fn dangerous_mode_ranks_by_growth() {
        let cfg = Config::default();
        let protect = protect_matcher(&cfg).unwrap();
        let targets = Matcher::new(&[]).unwrap();
        let mut growth = HashMap::new();
        growth.insert(31u32, 10_000.0);
        growth.insert(32u32, 100.0);
        let procs = vec![proc("a", 31, 1_000), proc("b", 32, 5_000)];
        let out = kill_candidates(&cfg, &procs, &protect, &targets, true, &growth);
        assert_eq!(out[0].pid, 31);
    }

    #[test]
    fn outside_targets_are_rejected_by_default() {
        let cfg = Config::default();
        let protect = protect_matcher(&cfg).unwrap();
        let targets = Matcher::new(&["firefox".to_string()]).unwrap();
        let procs = vec![proc("other", 41, 100)];
        assert!(
            kill_candidates(&cfg, &procs, &protect, &targets, false, &HashMap::new()).is_empty()
        );
        let mut relaxed = cfg.clone();
        relaxed.actions.allow_kill_outside_targets = true;
        assert_eq!(
            kill_candidates(&relaxed, &procs, &protect, &targets, false, &HashMap::new()).len(),
            1
        );
    }

    #[test]
    fn freeze_picks_largest_idle_process() {
        let mut cfg = Config::default();
        cfg.actions.min_rss_bytes = 100;
        let protect = protect_matcher(&cfg).unwrap();
        let mut busy = proc("busy", 51, 10_000);
        busy.cpu_usage = 90.0;
        let procs = vec![proc("small", 52, 200), proc("large", 53, 900), busy];
        let chosen = freeze_candidate(&cfg, &procs, &protect, &HashSet::new()).unwrap();
        assert_eq!(chosen.pid, 53);
        let frozen = HashSet::from([freeze_key(&chosen)]);
        assert_ne!(
            freeze_candidate(&cfg, &procs, &protect, &frozen)
                .unwrap()
                .pid,
            53
        );
    }

    #[test]
    fn trim_candidates_are_sorted_and_capped() {
        let mut cfg = Config::default();
        cfg.actions.min_rss_bytes = 0;
        let protect = protect_matcher(&cfg).unwrap();
        let procs: Vec<ProcInfo> = (0..12)
            .map(|index| proc(&format!("app{index}"), 100 + index, index as u64 * 10 + 10))
            .collect();
        let out = trim_candidates(&cfg, &procs, &protect);
        assert_eq!(out.len(), 8);
        assert!(out.windows(2).all(|pair| pair[0].rss >= pair[1].rss));
    }

    #[test]
    fn verdict_mapping_is_total() {
        assert_eq!(verdict_of(Decision::Normal), Verdict::Normal);
        let warn = Decision::Warn(Breach {
            metric: Metric::Ram,
            observed: 1.0,
            threshold: 10.0,
            unit: Unit::Percent,
            signal: None,
        });
        assert_eq!(verdict_of(warn), Verdict::Warn);
    }

    #[test]
    fn invalid_regex_is_reported() {
        assert!(Matcher::new(&["/(unclosed/".to_string()]).is_err());
    }

    #[test]
    fn kill_signal_is_copy_and_stable() {
        let signal = KillSignal::Term;
        assert_eq!(signal, KillSignal::Term);
        assert_ne!(signal, KillSignal::Kill);
    }
}
