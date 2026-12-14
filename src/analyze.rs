use crate::config::Config;
use crate::model::{ProcInfo, Snapshot, Verdict};
use crate::output::fmt_bytes;
use crate::runtime::{ModeDef, RiskProc};

#[derive(Debug, Clone)]
pub struct Analysis {
    pub score: u8,
    pub verdict: Verdict,
    pub recommendations: Vec<String>,
    pub risks: Vec<RiskProc>,
}

pub fn analyze(
    cfg: &Config,
    mode: &ModeDef,
    snapshot: &Snapshot,
    processes: &[ProcInfo],
) -> Analysis {
    let free_percent = snapshot.ram.free_percent();
    let used_percent = snapshot.ram.used_percent();
    let psi = snapshot
        .psi
        .map(|reading| reading.value(cfg.psi.kill_signal))
        .unwrap_or(0.0);
    let commit = snapshot
        .commit
        .map(|usage| usage.used_percent())
        .unwrap_or(0.0);
    let swap = snapshot
        .swap
        .map(|usage| usage.used_percent())
        .unwrap_or(0.0);
    let zram = snapshot
        .zram
        .map(|usage| usage.used_percent())
        .unwrap_or(0.0);
    let top_share = processes
        .iter()
        .map(|proc| proc.rss)
        .max()
        .map(|rss| {
            if snapshot.ram.total == 0 {
                0.0
            } else {
                rss as f64 * 100.0 / snapshot.ram.total as f64
            }
        })
        .unwrap_or(0.0);

    let raw = used_percent * 0.42
        + psi.min(100.0) * 0.28
        + commit * 0.12
        + swap * 0.08
        + zram * 0.05
        + top_share.min(30.0) * 0.15;
    let score = (raw * mode.sensitivity).clamp(0.0, 100.0).round() as u8;
    let verdict = if score >= 70 {
        Verdict::Critical
    } else if score >= 45 {
        Verdict::Warn
    } else {
        Verdict::Normal
    };

    let risks = rank_risks(snapshot, processes);
    let mut recommendations = Vec::new();
    if free_percent <= mode.ram_kill {
        recommendations.push(format!(
            "free memory {:.1}% is below kill threshold {:.1}%",
            free_percent, mode.ram_kill
        ));
    } else if free_percent <= mode.ram_warn {
        recommendations.push(format!(
            "free memory {:.1}% is below warn threshold {:.1}%",
            free_percent, mode.ram_warn
        ));
    }
    if psi >= mode.psi_kill {
        recommendations.push(format!(
            "memory pressure {psi:.1}% is critical (limit {:.1}%)",
            mode.psi_kill
        ));
    } else if psi >= mode.psi_warn {
        recommendations.push(format!(
            "memory pressure {psi:.1}% is elevated (warn {:.1}%)",
            mode.psi_warn
        ));
    }
    if commit >= cfg.ram.commit_kill_percent {
        recommendations.push(format!(
            "commit charge {commit:.1}% is above critical limit"
        ));
    } else if commit >= cfg.ram.commit_warn_percent {
        recommendations.push(format!("commit charge {commit:.1}% is elevated"));
    }
    if top_share >= 20.0 {
        if let Some(top) = risks.first() {
            recommendations.push(format!(
                "{} uses {} ({top_share:.1}% of total RAM)",
                top.name,
                fmt_bytes(top.rss)
            ));
        }
    }
    if !snapshot.compression.enabled && !snapshot.compression.detail.is_empty() {
        recommendations.push(format!(
            "compression inactive: {}",
            snapshot.compression.detail
        ));
    }
    if recommendations.is_empty() {
        recommendations.push("memory is stable; no action needed".to_string());
    }

    Analysis {
        score,
        verdict,
        recommendations,
        risks,
    }
}

fn rank_risks(snapshot: &Snapshot, processes: &[ProcInfo]) -> Vec<RiskProc> {
    let total = snapshot.ram.total.max(1);
    let mut risks: Vec<RiskProc> = processes
        .iter()
        .filter(|proc| proc.rss > 0)
        .map(|proc| {
            let share = proc.rss as f64 * 100.0 / total as f64;
            let oom = proc.oom_score.unwrap_or(0).clamp(0, 1000) as f64 / 10.0;
            let score = (share * 3.0 + oom * 0.5 + proc.cpu_usage.min(100.0) as f64 * 0.2)
                .clamp(0.0, 100.0)
                .round() as u8;
            RiskProc {
                pid: proc.pid,
                name: proc.display_name(),
                rss: proc.rss,
                score,
            }
        })
        .collect();
    risks.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| b.rss.cmp(&a.rss)));
    risks.truncate(6);
    risks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PsiReading, Usage};
    use crate::runtime::builtin_modes;

    fn low_memory_snapshot() -> Snapshot {
        Snapshot {
            ram: Usage {
                free: 400 * 1024 * 1024,
                total: 8 * 1024 * 1024 * 1024,
            },
            psi: Some(PsiReading {
                some_avg10: 70.0,
                ..PsiReading::default()
            }),
            swap: Some(Usage {
                free: 0,
                total: 1024 * 1024 * 1024,
            }),
            ..Snapshot::default()
        }
    }

    fn process(pid: u32, rss: u64) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: Some(1),
            name: format!("proc-{pid}"),
            exe: None,
            cmdline: String::new(),
            user: None,
            rss,
            virtual_mem: rss,
            cpu_usage: 5.0,
            start_time: 0,
            oom_score: Some(500),
            cgroup: None,
            status: "Sleeping".to_string(),
        }
    }

    #[test]
    fn low_memory_is_critical_and_names_risk() {
        let cfg = Config::default();
        let mode = builtin_modes(&cfg)
            .into_iter()
            .find(|mode| mode.name == "auto")
            .unwrap();
        let analysis = analyze(
            &cfg,
            &mode,
            &low_memory_snapshot(),
            &[process(10, 3 * 1024 * 1024 * 1024)],
        );
        assert_eq!(analysis.verdict, Verdict::Critical);
        assert!(analysis.score >= 70);
        assert!(analysis
            .recommendations
            .iter()
            .any(|line| line.contains("free memory")));
        assert_eq!(analysis.risks[0].pid, 10);
    }

    #[test]
    fn stable_memory_has_no_advice_noise() {
        let cfg = Config::default();
        let mode = builtin_modes(&cfg)
            .into_iter()
            .find(|mode| mode.name == "manual-safe")
            .unwrap();
        let snapshot = Snapshot {
            ram: Usage {
                free: 6 * 1024 * 1024 * 1024,
                total: 8 * 1024 * 1024 * 1024,
            },
            ..Snapshot::default()
        };
        let analysis = analyze(&cfg, &mode, &snapshot, &[]);
        assert_eq!(analysis.verdict, Verdict::Normal);
        assert_eq!(
            analysis.recommendations.first().map(String::as_str),
            Some("memory is stable; no action needed")
        );
    }

    #[test]
    fn sensitivity_changes_score() {
        let cfg = Config::default();
        let snapshot = low_memory_snapshot();
        let procs = [process(1, 1024 * 1024 * 1024)];
        let safe = analyze(
            &cfg,
            &builtin_modes(&cfg)
                .into_iter()
                .find(|mode| mode.name == "manual-safe")
                .unwrap(),
            &snapshot,
            &procs,
        );
        let aggressive = analyze(
            &cfg,
            &builtin_modes(&cfg)
                .into_iter()
                .find(|mode| mode.name == "manual-aggressive")
                .unwrap(),
            &snapshot,
            &procs,
        );
        assert!(aggressive.score > safe.score);
    }
}
