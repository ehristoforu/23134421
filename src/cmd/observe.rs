use crate::cli::{Cli, HistoryArgs, SortBy, StatusArgs, TopArgs};
use crate::config::Config;
use crate::history::HistoryLog;
use crate::model::ProcInfo;
use crate::{output, sys};
use anyhow::Result;
use std::collections::HashMap;
use std::time::Duration;

pub fn status(cli: &Cli, cfg: &Config, args: &StatusArgs) -> Result<()> {
    if args.watch {
        let interval = args
            .interval
            .as_deref()
            .map(humantime::parse_duration)
            .transpose()
            .map_err(|e| anyhow::anyhow!("invalid interval: {e}"))?
            .unwrap_or_else(|| Duration::from_millis(cfg.general.interval_ms));
        loop {
            let snap = sys::snapshot(cfg)?;
            println!("--- {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
            output::status(&snap, cfg, cli.json);
            std::thread::sleep(interval);
        }
    }
    let snap = sys::snapshot(cfg)?;
    output::status(&snap, cfg, cli.json);
    Ok(())
}

pub fn top(cli: &Cli, cfg: &Config, args: &TopArgs) -> Result<()> {
    let _ = cfg;
    let mut procs = sys::processes()?;
    match args.sort {
        SortBy::Rss => procs.sort_by(|a, b| b.rss.cmp(&a.rss)),
        SortBy::Cpu => procs.sort_by(|a, b| {
            b.cpu_usage
                .partial_cmp(&a.cpu_usage)
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        SortBy::Growth => {
            let first = sys::processes()?;
            std::thread::sleep(Duration::from_secs(1));
            let second = sys::processes()?;
            let growth = growth_map(&first, &second);
            procs.sort_by(|a, b| {
                growth
                    .get(&b.pid)
                    .copied()
                    .unwrap_or(0.0)
                    .partial_cmp(&growth.get(&a.pid).copied().unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
    }
    procs.truncate(args.limit);
    output::top(&procs, cli.json);
    Ok(())
}

fn growth_map(first: &[ProcInfo], second: &[ProcInfo]) -> HashMap<u32, f64> {
    let mut before = HashMap::new();
    for proc in first {
        before.insert(proc.pid, proc.rss);
    }
    let mut out = HashMap::new();
    for proc in second {
        if let Some(prev) = before.get(&proc.pid) {
            out.insert(proc.pid, proc.rss.saturating_sub(*prev) as f64);
        }
    }
    out
}

pub fn history(cli: &Cli, cfg: &Config, args: &HistoryArgs) -> Result<()> {
    let log = HistoryLog::new(cfg)?;
    let mut entries = log.read_last(args.limit.max(1))?;
    if let Some(since) = &args.since {
        let duration = humantime::parse_duration(since)
            .map_err(|e| anyhow::anyhow!("invalid --since: {e}"))?;
        let cutoff = crate::policy::now_ms() - duration.as_millis() as i64;
        entries.retain(|entry| entry.ts_ms >= cutoff);
    }
    output::history(&entries, cli.json);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, rss: u64) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: None,
            name: format!("p{pid}"),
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
    fn growth_map_ignores_new_and_shrinking_processes() {
        let first = vec![proc(1, 100), proc(2, 500), proc(3, 50)];
        let second = vec![proc(1, 150), proc(2, 400), proc(4, 999)];
        let growth = growth_map(&first, &second);
        assert_eq!(growth.get(&1), Some(&50.0));
        assert_eq!(growth.get(&2), Some(&0.0));
        assert!(!growth.contains_key(&3));
        assert!(!growth.contains_key(&4));
    }
}
