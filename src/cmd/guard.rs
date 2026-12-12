use crate::cli::{AdmitArgs, Cli, GuardArgs};
use crate::config::Config;
use crate::engine;
use crate::model::Snapshot;
use crate::sys;
use anyhow::Result;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub fn guard(cli: &Cli, cfg: &Config, args: &GuardArgs) -> Result<()> {
    let mut cfg = cfg.clone();
    if let Some(profile) = &args.profile {
        cfg.apply_profile(profile)?;
    }
    if args.dry_run {
        cfg.general.dry_run = true;
    }
    if args.once {
        let report = engine::run_once(cfg, args.dry_run)?;
        if !cli.json {
            println!("verdict: {:?}", report.verdict);
            for action in report.actions {
                println!("{action}");
            }
        } else if let Ok(text) = serde_json::to_string_pretty(&report.actions) {
            println!("{text}");
        }
        return Ok(());
    }
    engine::run_daemon(cfg, false, None)
}

pub fn run_service_loop(stop: &Arc<AtomicBool>) -> Result<()> {
    let cfg = Config::load(None, true)?;
    engine::run_daemon(cfg, false, Some(stop.clone()))
}

pub fn admission(cfg: &Config, snap: &Snapshot, need: u64) -> Result<u64, String> {
    let reserve = ((snap.ram.total as f64) * cfg.admit.reserve_percent / 100.0) as u64;
    let reserve = reserve.max(cfg.admit.reserve_bytes);
    let headroom = snap.ram.free.saturating_sub(reserve);
    if headroom < need {
        return Err(format!(
            "need {}, headroom {} (free {}, reserve {})",
            crate::output::fmt_bytes(need),
            crate::output::fmt_bytes(headroom),
            crate::output::fmt_bytes(snap.ram.free),
            crate::output::fmt_bytes(reserve)
        ));
    }
    if let Some(psi) = snap.psi {
        if psi.some_avg10 >= cfg.admit.deny_psi_some {
            return Err(format!(
                "memory pressure some.avg10={:.1} >= {:.1}",
                psi.some_avg10, cfg.admit.deny_psi_some
            ));
        }
    }
    if let Some(commit) = snap.commit {
        let used = commit.used_percent();
        if used >= cfg.admit.deny_commit_percent {
            return Err(format!(
                "commit used {:.1}% >= {:.1}%",
                used, cfg.admit.deny_commit_percent
            ));
        }
    }
    Ok(headroom)
}

pub fn admit(_cli: &Cli, cfg: &Config, args: &AdmitArgs) -> Result<i32> {
    let snap = sys::snapshot(cfg)?;
    let need = args
        .need
        .as_deref()
        .map(|raw| crate::config::parse_size(raw))
        .transpose()
        .map_err(|e| anyhow::anyhow!(e))?
        .unwrap_or(0);
    let headroom = match admission(cfg, &snap, need) {
        Ok(headroom) => headroom,
        Err(reason) => {
            println!("deny: {reason}");
            return Ok(75);
        }
    };
    println!(
        "admit: need {}, headroom {}, free {}",
        crate::output::fmt_bytes(need),
        crate::output::fmt_bytes(headroom),
        crate::output::fmt_bytes(snap.ram.free)
    );
    if args.command.is_empty() {
        return Ok(0);
    }
    let status = Command::new(&args.command[0])
        .args(&args.command[1..])
        .status()
        .map_err(|e| anyhow::anyhow!("cannot run {}: {e}", args.command[0]))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PsiReading, Usage};

    fn snapshot(free: u64, total: u64) -> Snapshot {
        Snapshot {
            ram: Usage { free, total },
            ..Snapshot::default()
        }
    }

    #[test]
    fn admission_reserves_memory_before_allowing() {
        let mut cfg = Config::default();
        cfg.admit.reserve_percent = 10.0;
        cfg.admit.reserve_bytes = 0;
        let snap = snapshot(2_000, 10_000);
        assert_eq!(admission(&cfg, &snap, 1_000).unwrap(), 1_000);
        assert!(admission(&cfg, &snap, 1_001).is_err());
    }

    #[test]
    fn admission_uses_the_larger_reserve() {
        let mut cfg = Config::default();
        cfg.admit.reserve_percent = 0.0;
        cfg.admit.reserve_bytes = 500;
        let snap = snapshot(1_000, 10_000);
        assert_eq!(admission(&cfg, &snap, 400).unwrap(), 500);
        assert!(admission(&cfg, &snap, 501).is_err());
    }

    #[test]
    fn psi_and_commit_can_deny_even_with_headroom() {
        let mut cfg = Config::default();
        cfg.admit.reserve_percent = 0.0;
        cfg.admit.reserve_bytes = 0;
        cfg.admit.deny_psi_some = 20.0;
        cfg.admit.deny_commit_percent = 90.0;
        let mut snap = snapshot(10_000, 10_000);
        snap.psi = Some(PsiReading {
            some_avg10: 25.0,
            ..PsiReading::default()
        });
        assert!(admission(&cfg, &snap, 0).unwrap_err().contains("pressure"));
        snap.psi = None;
        snap.commit = Some(Usage {
            free: 5,
            total: 100,
        });
        assert!(admission(&cfg, &snap, 0).unwrap_err().contains("commit"));
    }

    #[test]
    fn zero_need_still_respects_pressure() {
        let cfg = Config::default();
        let snap = snapshot(1_000, 10_000);
        assert!(admission(&cfg, &snap, 0).is_ok());
    }
}
