use crate::cli::{BloatCmd, CleanArgs, Cli, FreezeArgs, KillArgs, ProtectCmd, ThawArgs, TrimArgs};
use crate::config::Config;
use crate::history::{FrozenStore, HistoryLog};
use crate::model::{ActionReport, CleanOptions, FrozenEntry, HistoryEntry, KillSignal, ProcInfo};
use crate::policy;
use crate::sys;
use crate::{cmd, output};
use anyhow::Result;
use std::collections::HashMap;
use std::time::Duration;

fn record(cfg: &Config, report: &ActionReport, action: &str, result: &str, reason: Option<String>) {
    let log = match HistoryLog::new(cfg) {
        Ok(log) => log,
        Err(_) => return,
    };
    let _ = log.append(&HistoryEntry {
        ts_ms: policy::now_ms(),
        action: action.to_string(),
        target: report.target.clone(),
        pid: report.pid,
        start_time: report.start_time,
        cgroup: report.cgroup.clone(),
        result: result.to_string(),
        freed_bytes: report.freed_bytes,
        reason,
    });
}

pub fn clean(cli: &Cli, cfg: &Config, args: &CleanArgs) -> Result<()> {
    if !cfg!(windows)
        && (args.working_sets
            || args.system_working_sets
            || args.standby
            || args.modified
            || args.file_cache
            || args.registry
            || args.combine)
    {
        anyhow::bail!("working-set/standby/file-cache cleaning is supported on Windows only");
    }
    if cfg!(windows) && (args.caches || args.slab || args.compact) {
        anyhow::bail!("drop_caches/compact_memory cleaning is supported on Linux only");
    }
    let selected = args.working_sets
        || args.system_working_sets
        || args.standby
        || args.modified
        || args.file_cache
        || args.registry
        || args.combine
        || args.caches
        || args.slab
        || args.all
        || args.compact;
    if !selected {
        return clean_default(cli, cfg, args);
    }
    let destructive = args.system_working_sets
        || args.standby
        || args.modified
        || args.file_cache
        || args.registry
        || args.combine
        || args.caches
        || args.slab
        || args.all
        || args.compact;
    if destructive && !args.yes && !args.dry_run {
        println!("refusing destructive clean without --yes; add --yes to run");
        return Ok(());
    }
    let opts = CleanOptions {
        working_sets: args.working_sets,
        system_working_sets: args.system_working_sets,
        standby: args.standby,
        modified: args.modified,
        file_cache: args.file_cache,
        registry: args.registry,
        combine: args.combine,
        caches: args.caches,
        slab: args.slab,
        all: args.all,
        compact: args.compact,
        yes: args.yes,
        dry_run: args.dry_run,
    };
    let report = sys::clean(&opts)?;
    output::clean_report(&report, cli.json);
    Ok(())
}

fn clean_default(cli: &Cli, cfg: &Config, args: &CleanArgs) -> Result<()> {
    if cfg!(windows) {
        let opts = CleanOptions {
            working_sets: true,
            dry_run: args.dry_run,
            ..Default::default()
        };
        let report = sys::clean(&opts)?;
        output::clean_report(&report, cli.json);
        return Ok(());
    }
    let procs = sys::processes()?;
    let protect = policy::protect_matcher(cfg)?;
    let candidates: Vec<ProcInfo> = procs
        .into_iter()
        .filter(|p| !policy::is_protected(&protect, p))
        .collect();
    let mut total = 0u64;
    for proc in cmd::dedup_by_group(candidates) {
        if !cmd::is_idle(&proc, cfg) {
            continue;
        }
        if sys::trim(&proc, proc.rss / 2, args.dry_run).is_ok() {
            total += proc.rss / 2;
        }
    }
    println!(
        "safe reclaim: {}",
        if args.dry_run {
            "planned".to_string()
        } else {
            format!("reclaimed up to {}", crate::output::fmt_bytes(total))
        }
    );
    Ok(())
}

pub fn trim(cli: &Cli, cfg: &Config, args: &TrimArgs) -> Result<()> {
    let procs = sys::processes()?;
    let selected = cmd::resolve_selector(
        cfg,
        &procs,
        args.target.as_deref(),
        args.app.as_deref(),
        args.pid,
        args.idle,
    );
    if selected.is_empty() {
        anyhow::bail!("no matching processes");
    }
    let protect = policy::protect_matcher(cfg)?;
    let explicit = args
        .bytes
        .as_deref()
        .map(crate::config::parse_size)
        .transpose()
        .map_err(|e| anyhow::anyhow!(e))?;
    let mut total = 0u64;
    for proc in cmd::dedup_by_group(selected) {
        if policy::is_protected(&protect, &proc) {
            eprintln!("ramster: refusing protected {}", proc.display_name());
            continue;
        }
        let bytes = explicit.unwrap_or((proc.rss as f64 * args.fraction.clamp(0.05, 1.0)) as u64);
        match sys::trim(&proc, bytes.max(1), args.dry_run) {
            Ok(report) => {
                total += report.freed_bytes.unwrap_or(0);
                output::action_report(&report, cli.json);
                record(
                    cfg,
                    &report,
                    "trim",
                    if args.dry_run { "dry_run" } else { "trimmed" },
                    None,
                );
            }
            Err(error) => eprintln!("ramster: trim {} failed: {error}", proc.display_name()),
        }
    }
    if !cli.json {
        println!("total reclaimed up to {}", crate::output::fmt_bytes(total));
    }
    Ok(())
}

pub fn freeze(cli: &Cli, cfg: &Config, args: &FreezeArgs) -> Result<()> {
    let procs = sys::processes()?;
    let selected = cmd::resolve_selector(
        cfg,
        &procs,
        args.target.as_deref(),
        args.app.as_deref(),
        args.pid,
        false,
    );
    if selected.is_empty() {
        anyhow::bail!("no matching processes");
    }
    let protect = policy::protect_matcher(cfg)?;
    let hold_ms = args
        .hold
        .as_deref()
        .map(humantime::parse_duration)
        .transpose()
        .map_err(|e| anyhow::anyhow!("invalid --hold: {e}"))?
        .map(|d| d.as_millis() as i64);
    let mut store = FrozenStore::load(cfg)?;
    for proc in cmd::dedup_by_group(selected) {
        if policy::is_protected(&protect, &proc) {
            eprintln!("ramster: refusing protected {}", proc.display_name());
            continue;
        }
        match sys::freeze(&proc, args.tree) {
            Ok(handle) => {
                let now = policy::now_ms();
                let (pid, start_time, cgroup) = handle.snapshot();
                let entry = FrozenEntry {
                    key: handle.key(),
                    pid,
                    start_time,
                    cgroup,
                    name: handle.name().to_string(),
                    frozen_at_ms: now,
                    deadline_ms: hold_ms.map(|ms| now.saturating_add(ms)),
                };
                store.add(entry)?;
                let mut report = ActionReport::new("freeze", proc.display_name());
                report.pid = Some(proc.pid);
                report.start_time = Some(proc.start_time);
                report.cgroup = proc.cgroup.clone();
                output::action_report(&report, cli.json);
                record(cfg, &report, "freeze", "frozen", args.reason.clone());
            }
            Err(error) => eprintln!("ramster: freeze {} failed: {error}", proc.display_name()),
        }
    }
    Ok(())
}

pub fn thaw(cli: &Cli, cfg: &Config, args: &ThawArgs) -> Result<()> {
    let mut store = FrozenStore::load(cfg)?;
    let entries = if args.all {
        store.take_all()
    } else if let Some(target) = &args.target {
        store.find(target)
    } else {
        anyhow::bail!("give a target or --all");
    };
    if entries.is_empty() {
        println!("nothing frozen by ramster");
        return Ok(());
    }
    let mut count = 0;
    for entry in entries {
        if sys::thaw_entry(&entry).is_ok() {
            store.remove(&entry.key);
            count += 1;
            let mut report = ActionReport::new("thaw", entry.name.clone());
            report.pid = entry.pid;
            report.start_time = entry.start_time;
            report.cgroup = entry.cgroup.clone();
            output::action_report(&report, cli.json);
            record(cfg, &report, "thaw", "thawed", None);
        }
    }
    if store.entries().is_empty() || args.all {
        let _ = store.save();
    }
    if !cli.json {
        println!("thawed {count} item(s)");
    }
    Ok(())
}

pub fn undo(cli: &Cli, cfg: &Config) -> Result<()> {
    let mut store = FrozenStore::load(cfg)?;
    let Some(entry) = store
        .entries()
        .iter()
        .max_by_key(|entry| entry.frozen_at_ms)
        .cloned()
    else {
        println!("nothing frozen by ramster");
        return Ok(());
    };
    sys::thaw_entry(&entry)?;
    store.remove(&entry.key);
    let mut report = ActionReport::new("thaw", entry.name.clone());
    report.pid = entry.pid;
    report.start_time = entry.start_time;
    report.cgroup = entry.cgroup.clone();
    output::action_report(&report, cli.json);
    record(cfg, &report, "thaw", "undo", None);
    if !cli.json {
        println!("thawed {}", entry.name);
    }
    Ok(())
}

pub fn kill(cli: &Cli, cfg: &Config, args: &KillArgs) -> Result<()> {
    if args.dangerous {
        return kill_dangerous(cli, cfg, args);
    }
    if args.bloat {
        return bloat_kill(cli, cfg, args.yes, args.dry_run);
    }
    let Some(target) = &args.target else {
        anyhow::bail!("give a pid/name, --dangerous, or --bloat");
    };
    let procs = sys::processes()?;
    let selected = cmd::resolve_selector(cfg, &procs, Some(target.as_str()), None, None, false);
    if selected.is_empty() {
        anyhow::bail!("no matching processes");
    }
    let protect = policy::protect_matcher(cfg)?;
    let signal = cmd::parse_signal(args.signal);
    for proc in selected {
        if policy::is_protected(&protect, &proc) {
            anyhow::bail!("refusing protected process {}", proc.display_name());
        }
        if !args.yes {
            println!(
                "would kill {} (pid {}, {}) - add --yes to execute",
                proc.display_name(),
                proc.pid,
                crate::output::fmt_bytes(proc.rss)
            );
            continue;
        }
        let report = sys::kill_process(&proc, signal, args.tree, cfg.actions.sigterm_wait_ms)?;
        output::action_report(&report, cli.json);
        record(cfg, &report, "kill", "killed", None);
    }
    Ok(())
}

fn kill_dangerous(cli: &Cli, cfg: &Config, args: &KillArgs) -> Result<()> {
    let first = sys::processes()?;
    std::thread::sleep(Duration::from_secs(1));
    let second = sys::processes()?;
    let growth = growth_map(&first, &second);
    let protect = policy::protect_matcher(cfg)?;
    let kill_targets = policy::kill_matcher(cfg)?;
    let mut candidates =
        policy::kill_candidates(cfg, &second, &protect, &kill_targets, true, &growth);
    candidates.truncate(args.top.unwrap_or(5));
    if candidates.is_empty() {
        println!("no dangerous processes found");
        return Ok(());
    }
    for proc in candidates {
        if !args.yes {
            println!(
                "would kill {} (pid {}, rss {}, growth {}/s) - add --yes",
                proc.display_name(),
                proc.pid,
                crate::output::fmt_bytes(proc.rss),
                crate::output::fmt_bytes(growth.get(&proc.pid).copied().unwrap_or(0.0) as u64)
            );
            continue;
        }
        let report = sys::kill_process(
            &proc,
            cmd::parse_signal(args.signal),
            args.tree,
            cfg.actions.sigterm_wait_ms,
        )?;
        output::action_report(&report, cli.json);
        record(
            cfg,
            &report,
            "kill",
            "killed",
            Some("runaway growth".to_string()),
        );
    }
    Ok(())
}

fn growth_map(first: &[ProcInfo], second: &[ProcInfo]) -> HashMap<u32, f64> {
    let mut before = HashMap::new();
    for proc in first {
        before.insert(proc.pid, proc.rss);
    }
    second
        .iter()
        .filter_map(|proc| {
            before
                .get(&proc.pid)
                .map(|prev| (proc.pid, proc.rss.saturating_sub(*prev) as f64))
        })
        .collect()
}

pub fn protect(cli: &Cli, cfg: &Config, cmd: &ProtectCmd) -> Result<()> {
    let mut cfg = cfg.clone();
    match cmd {
        ProtectCmd::List => {
            for pattern in &cfg.actions.protect {
                println!("{pattern}");
            }
        }
        ProtectCmd::Add { pattern } => {
            if !cfg.actions.protect.iter().any(|p| p == pattern) {
                cfg.actions.protect.push(pattern.clone());
                cfg.save(cli.config.clone(), cli.system)?;
                println!("protected {pattern}");
            } else {
                println!("already protected {pattern}");
            }
        }
        ProtectCmd::Remove { pattern } => {
            let before = cfg.actions.protect.len();
            cfg.actions.protect.retain(|p| p != pattern);
            if cfg.actions.protect.len() != before {
                cfg.save(cli.config.clone(), cli.system)?;
                println!("removed {pattern}");
            } else {
                println!("not found {pattern}");
            }
        }
    }
    Ok(())
}

pub fn bloat(cli: &Cli, cfg: &Config, cmd: &BloatCmd) -> Result<()> {
    let procs = sys::processes()?;
    let candidates: Vec<ProcInfo> = procs
        .into_iter()
        .filter(|proc| policy::is_bloat(cfg, proc))
        .collect();
    match cmd {
        BloatCmd::List => {
            if candidates.is_empty() {
                println!("no known bloat processes running");
            } else {
                output::top(&candidates, cli.json);
            }
            Ok(())
        }
        BloatCmd::Freeze { yes, dry_run } => {
            if candidates.is_empty() {
                println!("no known bloat processes running");
                return Ok(());
            }
            if !*yes && !*dry_run {
                for proc in &candidates {
                    println!(
                        "would freeze {} (pid {}, {}) - add --yes",
                        proc.display_name(),
                        proc.pid,
                        crate::output::fmt_bytes(proc.rss)
                    );
                }
                return Ok(());
            }
            let mut store = FrozenStore::load(cfg)?;
            for proc in candidates {
                if *dry_run {
                    println!("would freeze {}", proc.display_name());
                    continue;
                }
                if let Ok(handle) = sys::freeze(&proc, false) {
                    let now = policy::now_ms();
                    let (pid, start_time, cgroup) = handle.snapshot();
                    store.add(FrozenEntry {
                        key: handle.key(),
                        pid,
                        start_time,
                        cgroup,
                        name: handle.name().to_string(),
                        frozen_at_ms: now,
                        deadline_ms: None,
                    })?;
                    println!("froze {}", proc.display_name());
                }
            }
            Ok(())
        }
        BloatCmd::Kill { yes, dry_run } => bloat_kill(cli, cfg, *yes, *dry_run),
    }
}

fn bloat_kill(cli: &Cli, cfg: &Config, yes: bool, dry_run: bool) -> Result<()> {
    let procs = sys::processes()?;
    let protect = policy::protect_matcher(cfg)?;
    let candidates: Vec<ProcInfo> = procs
        .into_iter()
        .filter(|proc| policy::is_bloat(cfg, proc) && !policy::is_protected(&protect, proc))
        .collect();
    if candidates.is_empty() {
        println!("no known bloat processes running");
        return Ok(());
    }
    for proc in candidates {
        if !yes || dry_run {
            println!(
                "would kill {} (pid {}, {}) - add --yes",
                proc.display_name(),
                proc.pid,
                crate::output::fmt_bytes(proc.rss)
            );
            continue;
        }
        let report =
            sys::kill_process(&proc, KillSignal::Term, false, cfg.actions.sigterm_wait_ms)?;
        output::action_report(&report, cli.json);
        record(cfg, &report, "kill", "killed", Some("bloat".to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProcInfo;

    fn proc(pid: u32, rss: u64) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: None,
            name: "app".to_string(),
            exe: None,
            cmdline: String::new(),
            user: None,
            rss,
            virtual_mem: 0,
            cpu_usage: 0.0,
            start_time: 1,
            oom_score: None,
            cgroup: None,
            status: "Run".to_string(),
        }
    }

    #[test]
    fn dangerous_growth_is_positive_only() {
        let first = vec![proc(1, 100), proc(2, 500)];
        let second = vec![proc(1, 400), proc(2, 300), proc(3, 900)];
        let growth = growth_map(&first, &second);
        assert_eq!(growth.get(&1), Some(&300.0));
        assert_eq!(growth.get(&2), Some(&0.0));
        assert!(!growth.contains_key(&3));
    }
}
