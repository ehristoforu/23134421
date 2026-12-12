use crate::cli::{AdmitArgs, Cli, GuardArgs};
use crate::config::Config;
use crate::engine;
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

pub fn admit(_cli: &Cli, cfg: &Config, args: &AdmitArgs) -> Result<i32> {
    let snap = sys::snapshot(cfg)?;
    let need = args
        .need
        .as_deref()
        .map(|raw| crate::config::parse_size(raw))
        .transpose()
        .map_err(|e| anyhow::anyhow!(e))?
        .unwrap_or(0);
    let reserve = ((snap.ram.total as f64) * cfg.admit.reserve_percent / 100.0) as u64;
    let reserve = reserve.max(cfg.admit.reserve_bytes);
    let headroom = snap.ram.free.saturating_sub(reserve);
    if headroom < need {
        println!(
            "deny: need {}, headroom {} (free {}, reserve {})",
            crate::output::fmt_bytes(need),
            crate::output::fmt_bytes(headroom),
            crate::output::fmt_bytes(snap.ram.free),
            crate::output::fmt_bytes(reserve)
        );
        return Ok(75);
    }
    if let Some(psi) = snap.psi {
        if psi.some_avg10 >= cfg.admit.deny_psi_some {
            println!(
                "deny: memory pressure some.avg10={:.1} >= {:.1}",
                psi.some_avg10, cfg.admit.deny_psi_some
            );
            return Ok(75);
        }
    }
    if let Some(commit) = snap.commit {
        let used = commit.used_percent();
        if used >= cfg.admit.deny_commit_percent {
            println!(
                "deny: commit used {:.1}% >= {:.1}%",
                used, cfg.admit.deny_commit_percent
            );
            return Ok(75);
        }
    }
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
