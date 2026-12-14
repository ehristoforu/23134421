use crate::config::Config;
use crate::history::{FrozenStore, HistoryLog};
use crate::model::{
    ActionKind, Breach, FreezeHandle, FrozenEntry, GrowthSample, HistoryEntry, KillSignal, Metric,
    ProcInfo, Snapshot, TickReport, Unit,
};
use crate::policy::{self, Decision, Matcher, PolicyState};
use crate::sys;
use anyhow::Result;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Engine {
    cfg: Config,
    protect: Matcher,
    kill_targets: Matcher,
    state: PolicyState,
    history: HistoryLog,
    frozen: FrozenStore,
    growth: HashMap<u32, GrowthSample>,
    dry_run: bool,
}

impl Engine {
    pub fn new(cfg: Config, dry_run: bool) -> Result<Self> {
        Self::build(cfg, dry_run, true)
    }

    pub fn attached(cfg: Config, dry_run: bool) -> Result<Self> {
        Self::build(cfg, dry_run, false)
    }

    fn build(cfg: Config, dry_run: bool, sweep_orphans: bool) -> Result<Self> {
        if cfg.compression.auto_enable && !dry_run {
            match sys::compression_status() {
                Ok(state) if state.enabled => {}
                Ok(_) => {
                    let opts = crate::model::CompressOptions {
                        backend: cfg.compression.backend,
                        algo: cfg.compression.algo.clone(),
                        size: format!("{}%", cfg.compression.size_percent),
                        max_pool_percent: cfg.compression.max_pool_percent,
                        persist: false,
                        yes: true,
                    };
                    match sys::compression_enable(&cfg, &opts) {
                        Ok(state) => eprintln!(
                            "ramster: compression enabled: {}",
                            state.backend.as_deref().unwrap_or("unknown")
                        ),
                        Err(error) => eprintln!("ramster: compression unavailable: {error:#}"),
                    }
                }
                Err(error) => eprintln!("ramster: compression status failed: {error:#}"),
            }
        }
        let protect = policy::protect_matcher(&cfg)?;
        let kill_targets = policy::kill_matcher(&cfg)?;
        let history = HistoryLog::new(&cfg)?;
        let mut frozen = FrozenStore::load(&cfg)?;
        if sweep_orphans {
            let orphans = frozen.take_all();
            for entry in &orphans {
                if sys::thaw_entry(entry).is_ok() {
                    eprintln!("ramster: startup thawed {}", entry.name);
                }
            }
        }
        Ok(Self {
            cfg,
            protect,
            kill_targets,
            state: PolicyState::default(),
            history,
            frozen,
            growth: HashMap::new(),
            dry_run,
        })
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn tick(&mut self) -> Result<TickReport> {
        self.frozen.reload()?;
        let procs = sys::processes()?;
        self.enforce_limits(&procs);
        let snap = sys::snapshot(&self.cfg)?;
        self.update_growth(&procs);
        let now = policy::now_ms();
        let decision = policy::evaluate(&self.cfg, &snap, &mut self.state, now);
        let mut report = TickReport {
            verdict: policy::verdict_of(decision),
            actions: Vec::new(),
        };
        match decision {
            Decision::Normal => {
                self.maybe_thaw(&snap, now, &mut report)?;
            }
            Decision::Warn(breach) => {
                self.on_warn(&breach, &mut report);
                self.maybe_thaw(&snap, now, &mut report)?;
            }
            Decision::Critical(breach) => {
                self.relieve(&snap, &procs, &breach, now, &mut report)?;
                let fresh = sys::snapshot(&self.cfg)?;
                self.maybe_thaw(&fresh, now, &mut report)?;
            }
        }
        Ok(report)
    }

    fn update_growth(&mut self, procs: &[ProcInfo]) {
        let now = Instant::now();
        let mut next = HashMap::with_capacity(procs.len());
        for proc in procs {
            let (growth_bps, at) = match self.growth.get(&proc.pid) {
                Some(prev) => {
                    let secs = now
                        .duration_since(prev.at.unwrap_or(now))
                        .as_secs_f64()
                        .max(0.001);
                    let bps = if proc.rss >= prev.rss {
                        (proc.rss - prev.rss) as f64 / secs
                    } else {
                        0.0
                    };
                    (bps, now)
                }
                None => (0.0, now),
            };
            next.insert(
                proc.pid,
                GrowthSample {
                    rss: proc.rss,
                    at: Some(at),
                    growth_bps,
                },
            );
        }
        self.growth = next;
    }

    fn growth_scores(&self) -> HashMap<u32, f64> {
        self.growth
            .iter()
            .map(|(pid, sample)| (*pid, sample.growth_bps))
            .collect()
    }

    fn enforce_limits(&self, procs: &[ProcInfo]) {
        if cfg!(windows) {
            return;
        }
        for (name, rule) in &self.cfg.limits {
            let matching: Vec<&ProcInfo> = procs
                .iter()
                .filter(|proc| {
                    proc.name.eq_ignore_ascii_case(name)
                        || proc
                            .exe_name()
                            .map(|value| value.eq_ignore_ascii_case(name))
                            .unwrap_or(false)
                })
                .collect();
            if matching.is_empty() {
                continue;
            }
            let all_limited = matching.iter().all(|proc| {
                proc.cgroup
                    .as_deref()
                    .map(|cgroup| cgroup.contains("/ramster/"))
                    .unwrap_or(false)
            });
            if all_limited {
                continue;
            }
            let pids: Vec<u32> = matching.iter().map(|proc| proc.pid).collect();
            let _ = sys::limit_app(name, &pids, rule.memory, rule.cpu_percent, rule.swap);
        }
    }

    fn relieve(
        &mut self,
        snap: &Snapshot,
        procs: &[ProcInfo],
        breach: &Breach,
        now: i64,
        report: &mut TickReport,
    ) -> Result<()> {
        let target = policy::target_bytes(&self.cfg, snap, breach);
        let mut freed = 0u64;
        let order = self.cfg.actions.order.clone();

        if order.contains(&ActionKind::Trim) {
            let candidates = policy::trim_candidates(&self.cfg, procs, &self.protect);
            for proc in candidates {
                if freed >= target {
                    break;
                }
                let need = target - freed;
                match sys::trim(&proc, need, self.dry_run) {
                    Ok(result) => {
                        let amount = result.freed_bytes.unwrap_or(0);
                        freed = freed.saturating_add(amount);
                        report.actions.push(format!(
                            "trim {} ({})",
                            result.target,
                            crate::output::fmt_bytes(amount)
                        ));
                        self.record(
                            "trim",
                            &result.target,
                            result.pid,
                            result.start_time,
                            result.cgroup.clone(),
                            if self.dry_run { "dry_run" } else { "trimmed" },
                            Some(amount),
                            None,
                        );
                    }
                    Err(error) => {
                        report
                            .actions
                            .push(format!("trim {} failed: {error}", proc.display_name()));
                    }
                }
            }
            if !self.dry_run && freed > 0 {
                sys::sleep_ms(1000);
            }
            let current = sys::snapshot(&self.cfg)?;
            if policy::is_critical(&self.cfg, &current).is_none() {
                self.state.last_action_ms = now;
                return Ok(());
            }
        }

        if order.contains(&ActionKind::Freeze)
            && self.frozen.entries().len() < self.cfg.actions.freeze_max_apps
        {
            let keys = self.frozen.keys();
            if let Some(proc) = policy::freeze_candidate(&self.cfg, procs, &self.protect, &keys) {
                if self.dry_run {
                    report.actions.push(format!(
                        "would freeze {} ({})",
                        proc.display_name(),
                        policy::freeze_key(&proc)
                    ));
                    self.state.last_action_ms = now;
                    return Ok(());
                }
                match sys::freeze(&proc, true) {
                    Ok(handle) => {
                        let _ = sys::reclaim_after_freeze(&handle, proc.rss / 2);
                        let entry = self.freeze_entry(&handle, now, true);
                        self.frozen.add(entry.clone())?;
                        report.actions.push(format!(
                            "freeze {} ({})",
                            proc.display_name(),
                            entry.key
                        ));
                        self.record(
                            "freeze",
                            &proc.display_name(),
                            entry.pid,
                            entry.start_time,
                            entry.cgroup.clone(),
                            if self.dry_run { "dry_run" } else { "frozen" },
                            Some(proc.rss / 2),
                            None,
                        );
                        if !self.dry_run && self.cfg.general.notify {
                            crate::notify::send(
                                "ramster: paused background app",
                                &format!(
                                    "Frozen {} to relieve memory pressure",
                                    proc.display_name()
                                ),
                            );
                        }
                    }
                    Err(error) => {
                        report
                            .actions
                            .push(format!("freeze {} failed: {error}", proc.display_name()));
                    }
                }
                let current = sys::snapshot(&self.cfg)?;
                if policy::is_critical(&self.cfg, &current).is_none() {
                    self.state.last_action_ms = now;
                    return Ok(());
                }
            }
        }

        if order.contains(&ActionKind::Kill) {
            let scores = self.growth_scores();
            let candidates = policy::kill_candidates(
                &self.cfg,
                procs,
                &self.protect,
                &self.kill_targets,
                false,
                &scores,
            );
            let mut killed = 0usize;
            for proc in candidates {
                if freed >= target || killed >= 64 {
                    break;
                }
                if self.dry_run {
                    freed = freed.saturating_add(proc.rss);
                    killed += 1;
                    report.actions.push(format!(
                        "would kill {} (pid {}, {})",
                        proc.display_name(),
                        proc.pid,
                        crate::output::fmt_bytes(proc.rss)
                    ));
                    continue;
                }
                match sys::kill_process(
                    &proc,
                    KillSignal::Term,
                    true,
                    self.cfg.actions.sigterm_wait_ms,
                ) {
                    Ok(result) => {
                        let amount = result.freed_bytes.unwrap_or(proc.rss);
                        freed = freed.saturating_add(amount);
                        killed += 1;
                        self.state.last_kill_ms = now;
                        self.state.psi_kill_latched = true;
                        report.actions.push(format!(
                            "kill {} (pid {}, {})",
                            proc.display_name(),
                            proc.pid,
                            crate::output::fmt_bytes(amount)
                        ));
                        self.record(
                            "kill",
                            &proc.display_name(),
                            Some(proc.pid),
                            Some(proc.start_time),
                            proc.cgroup.clone(),
                            "killed",
                            Some(amount),
                            Some("memory pressure".to_string()),
                        );
                        if self.cfg.general.notify {
                            crate::notify::send(
                                "ramster: killed a memory hog",
                                &format!(
                                    "{} (pid {}) used {}",
                                    proc.display_name(),
                                    proc.pid,
                                    crate::output::fmt_bytes(amount)
                                ),
                            );
                        }
                    }
                    Err(error) => {
                        report
                            .actions
                            .push(format!("kill {} failed: {error}", proc.display_name()));
                    }
                }
                sys::sleep_ms(1000);
            }
        }

        self.state.last_action_ms = now;
        Ok(())
    }

    fn freeze_entry(&self, handle: &FreezeHandle, now: i64, timed: bool) -> FrozenEntry {
        let (pid, start_time, cgroup) = handle.snapshot();
        FrozenEntry {
            key: handle.key(),
            pid,
            start_time,
            cgroup,
            name: handle.name().to_string(),
            frozen_at_ms: now,
            deadline_ms: timed
                .then_some(now.saturating_add((self.cfg.actions.freeze_hold_secs as i64) * 1000)),
        }
    }

    fn on_warn(&mut self, breach: &Breach, report: &mut TickReport) {
        let text = breach_text(breach);
        if self.cfg.general.notify && !self.dry_run {
            crate::notify::send("ramster: memory pressure", &text);
        }
        self.record(
            "warn",
            &breach.metric.to_string(),
            None,
            None,
            None,
            &text,
            None,
            None,
        );
        report.actions.push(text);
    }

    fn maybe_thaw(&mut self, snap: &Snapshot, now: i64, report: &mut TickReport) -> Result<()> {
        if policy::is_critical(&self.cfg, snap).is_some() {
            return Ok(());
        }
        let expired: Vec<FrozenEntry> = self
            .frozen
            .entries()
            .iter()
            .filter(|entry| entry.deadline_ms.map(|d| now >= d).unwrap_or(false))
            .cloned()
            .collect();
        for entry in expired {
            if sys::thaw_entry(&entry).is_ok() {
                self.frozen.remove(&entry.key);
                self.record(
                    "thaw",
                    &entry.name,
                    entry.pid,
                    entry.start_time,
                    entry.cgroup.clone(),
                    "thawed",
                    None,
                    None,
                );
                report.actions.push(format!("thaw {}", entry.name));
                if self.cfg.general.notify && !self.dry_run {
                    crate::notify::send(
                        "ramster: resumed background app",
                        &format!("{} is running again", entry.name),
                    );
                }
            }
        }
        Ok(())
    }

    fn record(
        &self,
        action: &str,
        target: &str,
        pid: Option<u32>,
        start_time: Option<u64>,
        cgroup: Option<String>,
        result: &str,
        freed_bytes: Option<u64>,
        reason: Option<String>,
    ) {
        let entry = HistoryEntry {
            ts_ms: policy::now_ms(),
            action: action.to_string(),
            target: target.to_string(),
            pid,
            start_time,
            cgroup,
            result: result.to_string(),
            freed_bytes,
            reason,
        };
        let _ = self.history.append(&entry);
    }
}

fn breach_text(breach: &Breach) -> String {
    let metric = match breach.metric {
        Metric::Ram => "RAM",
        Metric::Swap => "swap",
        Metric::Zram => "zram",
        Metric::Psi => "PSI",
        Metric::Commit => "commit",
    };
    match breach.unit {
        Unit::Percent => format!(
            "{metric} at {:.1}% (threshold {:.1}%)",
            breach.observed, breach.threshold
        ),
        Unit::Bytes => format!(
            "{metric} free {} (threshold {})",
            crate::output::fmt_bytes(breach.observed as u64),
            crate::output::fmt_bytes(breach.threshold as u64)
        ),
    }
}

pub fn run_daemon(cfg: Config, once: bool, stop: Option<Arc<AtomicBool>>) -> Result<()> {
    let dry_run = cfg.general.dry_run;
    let interval = Duration::from_millis(cfg.general.interval_ms);
    let mut engine = Engine::new(cfg, dry_run)?;
    loop {
        if stop
            .as_ref()
            .map(|flag| flag.load(Ordering::SeqCst))
            .unwrap_or(false)
        {
            break;
        }
        if let Err(error) = engine.tick() {
            eprintln!("ramster: guard tick failed: {error:#}");
        }
        if once {
            break;
        }
        std::thread::sleep(interval);
    }
    Ok(())
}

pub fn run_once(cfg: Config, dry_run: bool) -> Result<TickReport> {
    let mut engine = Engine::new(cfg, dry_run)?;
    engine.tick()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breach_text_formats_percent_and_bytes() {
        let percent = Breach {
            metric: Metric::Ram,
            observed: 9.5,
            threshold: 10.0,
            unit: Unit::Percent,
            signal: None,
        };
        assert_eq!(breach_text(&percent), "RAM at 9.5% (threshold 10.0%)");
        let bytes = Breach {
            metric: Metric::Psi,
            observed: 512.0 * 1024.0 * 1024.0,
            threshold: 1024.0 * 1024.0 * 1024.0,
            unit: Unit::Bytes,
            signal: None,
        };
        assert_eq!(
            breach_text(&bytes),
            "PSI free 512.0 MiB (threshold 1.00 GiB)"
        );
    }

    #[test]
    fn breach_text_covers_every_metric() {
        for (metric, label) in [
            (Metric::Ram, "RAM"),
            (Metric::Swap, "swap"),
            (Metric::Zram, "zram"),
            (Metric::Psi, "PSI"),
            (Metric::Commit, "commit"),
        ] {
            let breach = Breach {
                metric,
                observed: 1.0,
                threshold: 2.0,
                unit: Unit::Percent,
                signal: None,
            };
            assert!(breach_text(&breach).starts_with(label));
        }
    }
}
