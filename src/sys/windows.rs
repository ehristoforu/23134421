#![cfg(windows)]

use crate::config::Config;
use crate::model::{
    ActionReport, CleanOptions, CleanReport, CompressOptions, CompressionState, FreezeHandle,
    KillSignal, LimitOptions, ProcInfo, Snapshot, Usage,
};
use crate::sys::winjob;
use crate::sys::winmem;
use crate::sys::winproc;
use std::process::Command;
use std::time::Duration;

pub fn default_protected() -> &'static [&'static str] {
    winproc::default_protected()
}

pub fn default_bloat() -> &'static [&'static str] {
    winproc::default_bloat()
}

pub fn is_elevated() -> bool {
    winmem::is_elevated()
}

pub fn foreground_pid() -> Option<u32> {
    winproc::foreground_pid()
}

fn is_protected_name(name: &str) -> bool {
    default_protected()
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

pub fn snapshot(_cfg: &Config) -> anyhow::Result<Snapshot> {
    let mem = winmem::memory_info();
    let perf = winmem::perf_info();
    let page = perf.page_size.max(1);
    let commit = if perf.commit_limit > 0 {
        let limit_bytes = perf.commit_limit.saturating_mul(page);
        let used_bytes = perf.commit_total.saturating_mul(page);
        Some(Usage {
            free: limit_bytes.saturating_sub(used_bytes),
            total: limit_bytes,
        })
    } else {
        None
    };
    Ok(Snapshot {
        ram: Usage {
            free: mem.available_physical,
            total: mem.total_physical,
        },
        ram_available: mem.available_physical,
        ram_anon: 0,
        ram_reclaimable: 0,
        swap: None,
        zram: None,
        psi: None,
        commit,
        memory_load_percent: Some(mem.memory_load as f64),
        compression: CompressionState {
            backend: Some("windows".to_string()),
            enabled: false,
            detail: "run `ramster compress status`".to_string(),
        },
    })
}

pub fn enrich_processes(_procs: &mut [ProcInfo]) {}

fn powershell(script: &str) -> Result<String, String> {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|e| format!("cannot run powershell: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

pub fn compression_status() -> anyhow::Result<CompressionState> {
    let value = powershell("(Get-MMAgent).MemoryCompression").map_err(|e| anyhow::anyhow!(e))?;
    let enabled = value.eq_ignore_ascii_case("true");
    Ok(CompressionState {
        backend: Some("mmagent".to_string()),
        enabled,
        detail: format!("Memory Compression: {value}"),
    })
}

pub fn compression_enable(
    _cfg: &Config,
    _opts: &CompressOptions,
) -> anyhow::Result<CompressionState> {
    let state = compression_status()?;
    if state.enabled {
        return Ok(state);
    }
    if !is_elevated() {
        anyhow::bail!("changing memory compression requires Administrator");
    }
    powershell("Enable-MMAgent -MemoryCompression").map_err(|e| anyhow::anyhow!(e))?;
    compression_status()
}

pub fn compression_disable(_cfg: &Config) -> anyhow::Result<CompressionState> {
    if !is_elevated() {
        anyhow::bail!("changing memory compression requires Administrator");
    }
    powershell("Disable-MMAgent -MemoryCompression").map_err(|e| anyhow::anyhow!(e))?;
    compression_status()
}

pub fn clean(opts: &CleanOptions) -> anyhow::Result<CleanReport> {
    let before = winmem::memory_info().available_physical;
    let mut report = CleanReport::default();
    let all = opts.all;
    if all || opts.working_sets {
        if opts.dry_run {
            report
                .operations
                .push("would empty idle process working sets".to_string());
        } else {
            let procs = crate::sys::processes().unwrap_or_default();
            let mut done = 0usize;
            for proc in procs.iter().filter(|p| {
                !is_protected_name(&p.name) && p.cpu_usage < 2.0 && p.rss >= 50 * 1024 * 1024
            }) {
                if winproc::empty_working_set(proc.pid).is_ok() {
                    done += 1;
                }
            }
            report
                .operations
                .push(format!("emptied working sets for {done} idle processes"));
        }
    }
    if all || opts.system_working_sets {
        if opts.dry_run {
            report
                .operations
                .push("would call MemoryEmptyWorkingSets".to_string());
        } else {
            winmem::empty_working_sets_system().map_err(|e| anyhow::anyhow!(e))?;
            report
                .operations
                .push("emptied system working sets".to_string());
        }
    }
    if all || opts.standby {
        if opts.dry_run {
            report
                .operations
                .push("would purge standby list".to_string());
        } else {
            winmem::purge_standby_list().map_err(|e| anyhow::anyhow!(e))?;
            report.operations.push("purged standby list".to_string());
        }
    }
    if all || opts.modified {
        if opts.dry_run {
            report
                .operations
                .push("would flush modified page list".to_string());
        } else {
            winmem::flush_modified_list().map_err(|e| anyhow::anyhow!(e))?;
            report
                .operations
                .push("flushed modified page list".to_string());
        }
    }
    if all || opts.file_cache {
        if opts.dry_run {
            report
                .operations
                .push("would empty system file cache".to_string());
        } else {
            winmem::empty_file_cache().map_err(|e| anyhow::anyhow!(e))?;
            report
                .operations
                .push("emptied system file cache".to_string());
        }
    }
    if all || opts.registry {
        if opts.dry_run {
            report
                .operations
                .push("would flush registry cache".to_string());
        } else {
            winmem::flush_registry().map_err(|e| anyhow::anyhow!(e))?;
            report.operations.push("flushed registry cache".to_string());
        }
    }
    if all || opts.combine {
        if opts.dry_run {
            report
                .operations
                .push("would combine identical memory pages".to_string());
        } else {
            let pages = winmem::combine_memory_pages().map_err(|e| anyhow::anyhow!(e))?;
            report
                .operations
                .push(format!("combined {pages} memory pages"));
        }
    }
    if report.operations.is_empty() {
        report
            .operations
            .push("nothing selected; use --working-sets/--standby/--all".to_string());
    }
    if !opts.dry_run {
        let after = winmem::memory_info().available_physical;
        report.freed_bytes = Some(after.saturating_sub(before));
    }
    Ok(report)
}

pub fn trim(proc: &ProcInfo, _bytes: u64, dry_run: bool) -> anyhow::Result<ActionReport> {
    let mut report = ActionReport::new("trim", proc.display_name());
    report.pid = Some(proc.pid);
    report.start_time = Some(proc.start_time);
    report.dry_run = dry_run;
    if dry_run {
        report
            .details
            .push("would call EmptyWorkingSet".to_string());
        return Ok(report);
    }
    winproc::empty_working_set(proc.pid).map_err(|e| anyhow::anyhow!(e))?;
    report.freed_bytes = Some(proc.rss / 2);
    report.details.push("EmptyWorkingSet".to_string());
    Ok(report)
}

pub fn freeze(proc: &ProcInfo, _tree: bool) -> anyhow::Result<FreezeHandle> {
    winproc::freeze(proc).map_err(|e| anyhow::anyhow!(e))
}

pub fn reclaim_after_freeze(handle: &FreezeHandle, _bytes: u64) -> anyhow::Result<()> {
    if let FreezeHandle::Pid { pid, .. } = handle {
        winproc::empty_working_set(*pid).map_err(|e| anyhow::anyhow!(e))?;
    }
    Ok(())
}

pub fn thaw_entry(entry: &crate::model::FrozenEntry) -> anyhow::Result<()> {
    winproc::thaw_entry(entry).map_err(|e| anyhow::anyhow!(e))
}

pub fn kill_process(
    proc: &ProcInfo,
    signal: KillSignal,
    tree: bool,
    wait_ms: u64,
) -> anyhow::Result<ActionReport> {
    winproc::kill_process(proc, signal, tree, wait_ms).map_err(|e| anyhow::anyhow!(e))
}

pub fn thaw_all(entries: &[crate::model::FrozenEntry]) -> anyhow::Result<usize> {
    let mut count = 0;
    for entry in entries {
        if winproc::thaw_entry(entry).is_ok() {
            count += 1;
        }
    }
    Ok(count)
}

pub fn run_limited(opts: &LimitOptions) -> anyhow::Result<i32> {
    winjob::run_limited(opts)
}

pub fn limit_app(
    app: &str,
    pids: &[u32],
    memory: Option<u64>,
    cpu: Option<u32>,
    swap: Option<u64>,
) -> anyhow::Result<std::path::PathBuf> {
    winjob::limit_app(app, pids, memory, cpu, swap)
}

pub fn unlimit_app(app: &str) -> anyhow::Result<()> {
    winjob::unlimit_app(app)
}

pub fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::{winmem, winproc};

    #[test]
    fn platform_windows_memory_info_is_sane() {
        let memory = winmem::memory_info();
        assert!(memory.total_physical > 0);
        assert!(memory.available_physical <= memory.total_physical);
        assert!(memory.memory_load <= 100);
    }

    #[test]
    fn platform_windows_snapshot_has_ram_and_commit() {
        let snap = snapshot(&Config::default()).unwrap();
        assert!(snap.ram.total > 0);
        assert!(snap.commit.is_some());
    }

    #[test]
    fn platform_windows_protected_list_covers_critical_processes() {
        let list = default_protected();
        for name in ["lsass.exe", "csrss.exe", "winlogon.exe", "dwm.exe"] {
            assert!(list.contains(&name), "{name}");
        }
        assert!(!default_bloat().is_empty());
    }

    #[test]
    fn platform_windows_queries_do_not_panic() {
        let _ = is_elevated();
        let _ = foreground_pid();
        let _ = winproc::default_bloat();
    }
}
