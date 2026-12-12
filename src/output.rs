use crate::config::Config;
use crate::model::{ActionReport, CleanReport, HistoryEntry, ProcInfo, Snapshot};

pub fn fmt_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;
    let value = bytes as f64;
    if value >= TIB {
        format!("{:.2} TiB", value / TIB)
    } else if value >= GIB {
        format!("{:.2} GiB", value / GIB)
    } else if value >= MIB {
        format!("{:.1} MiB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn status(snap: &Snapshot, cfg: &Config, json: bool) {
    if json {
        if let Ok(text) = serde_json::to_string_pretty(snap) {
            println!("{text}");
        }
        return;
    }
    let ram = snap.ram;
    println!(
        "RAM    {:>10} / {:<10} {:>6.1}% used   free {:>10}   warn<{:.1}% kill<{:.1}%",
        fmt_bytes(ram.used()),
        fmt_bytes(ram.total),
        ram.used_percent(),
        fmt_bytes(ram.free),
        cfg.ram.warn_min_free_percent,
        cfg.ram.kill_min_free_percent
    );
    if let Some(swap) = snap.swap {
        println!(
            "SWAP   {:>10} / {:<10} {:>6.1}% used   free {:>10}",
            fmt_bytes(swap.used()),
            fmt_bytes(swap.total),
            swap.used_percent(),
            fmt_bytes(swap.free)
        );
    }
    if let Some(zram) = snap.zram {
        println!(
            "ZRAM   {:>10} / {:<10} {:>6.1}% used   free {:>10}",
            fmt_bytes(zram.used()),
            fmt_bytes(zram.total),
            zram.used_percent(),
            fmt_bytes(zram.free)
        );
    }
    if let Some(commit) = snap.commit {
        println!(
            "COMMIT {:>10} / {:<10} {:>6.1}% used   free {:>10}",
            fmt_bytes(commit.used()),
            fmt_bytes(commit.total),
            commit.used_percent(),
            fmt_bytes(commit.free)
        );
    }
    if let Some(load) = snap.memory_load_percent {
        println!("LOAD   {load:.1}% physical memory load");
    }
    if let Some(psi) = snap.psi {
        println!(
            "PSI    some {:>5.1}%  full {:>5.1}%   warn>{} kill>{}",
            psi.some_avg10, psi.full_avg10, cfg.psi.warn_max_percent, cfg.psi.kill_max_percent
        );
    }
    println!(
        "COMP   {} {}",
        snap.compression.backend.as_deref().unwrap_or("none"),
        snap.compression.detail
    );
}

pub fn top(procs: &[ProcInfo], json: bool) {
    if json {
        if let Ok(text) = serde_json::to_string_pretty(procs) {
            println!("{text}");
        }
        return;
    }
    println!(
        "{:>7} {:>10} {:>7} {:>6} {}",
        "PID", "RSS", "CPU%", "OOM", "NAME"
    );
    for proc in procs {
        println!(
            "{:>7} {:>10} {:>7.1} {:>6} {}",
            proc.pid,
            fmt_bytes(proc.rss),
            proc.cpu_usage,
            proc.oom_score
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".to_string()),
            proc.display_name()
        );
    }
}

pub fn action_report(report: &ActionReport, json: bool) {
    if json {
        if let Ok(text) = serde_json::to_string_pretty(report) {
            println!("{text}");
        }
        return;
    }
    println!(
        "{}: {} (pid {}, freed {})",
        report.action,
        report.target,
        report
            .pid
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_string()),
        report
            .freed_bytes
            .map(fmt_bytes)
            .unwrap_or_else(|| "-".to_string())
    );
    for detail in &report.details {
        println!("  {detail}");
    }
}

pub fn clean_report(report: &CleanReport, json: bool) {
    if json {
        if let Ok(text) = serde_json::to_string_pretty(report) {
            println!("{text}");
        }
        return;
    }
    for operation in &report.operations {
        println!("{operation}");
    }
    if let Some(freed) = report.freed_bytes {
        println!("available memory gained: {}", fmt_bytes(freed));
    }
}

pub fn history(entries: &[HistoryEntry], json: bool) {
    if json {
        if let Ok(text) = serde_json::to_string_pretty(entries) {
            println!("{text}");
        }
        return;
    }
    for entry in entries {
        println!(
            "{}  {:<8} {:<24} pid={} result={}{}",
            entry.ts_ms,
            entry.action,
            entry.target,
            entry
                .pid
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".to_string()),
            entry.result,
            entry
                .freed_bytes
                .map(|v| format!(" freed={}", fmt_bytes(v)))
                .unwrap_or_default()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::fmt_bytes;

    #[test]
    fn bytes_format_boundaries() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(1023), "1023 B");
        assert_eq!(fmt_bytes(1024), "1.0 KiB");
        assert_eq!(fmt_bytes(1024 * 1024), "1.0 MiB");
        assert_eq!(fmt_bytes(3 * 1024 * 1024 * 1024), "3.00 GiB");
        assert_eq!(fmt_bytes(2 * 1024_u64.pow(4)), "2.00 TiB");
    }
}
