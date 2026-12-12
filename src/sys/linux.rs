use crate::config::Config;
use crate::model::{
    ActionReport, CleanOptions, CleanReport, CompressOptions, CompressionState, FreezeHandle,
    KillSignal, LimitOptions, ProcInfo, Snapshot, Usage,
};
use crate::sys::{cgroup, procfs, zram};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

pub fn default_protected() -> &'static [&'static str] {
    &[
        "systemd",
        "init",
        "gnome-shell",
        "plasmashell",
        "kwin_x11",
        "kwin_wayland",
        "Xorg",
        "Xwayland",
        "dbus-daemon",
        "pipewire",
        "wireplumber",
        "sshd",
    ]
}

pub fn default_bloat() -> &'static [&'static str] {
    &[]
}

pub fn is_elevated() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub fn foreground_pid() -> Option<u32> {
    None
}

pub fn snapshot(cfg: &Config) -> anyhow::Result<Snapshot> {
    let mem =
        procfs::read_meminfo().map_err(|e| anyhow::anyhow!("cannot read /proc/meminfo: {e}"))?;
    let swaps = procfs::read_swaps().unwrap_or_default();
    let base = if cfg.ram.percent_base == "mem_total" {
        mem.total
    } else {
        mem.available.saturating_add(mem.anon_pages)
    };
    let discount = mem.kreclaimable as f64 * (1.0 - cfg.ram.reclaimable_as_free_ratio);
    let free = mem.available.saturating_sub(discount as u64);
    let psi = procfs::read_psi().ok();
    Ok(Snapshot {
        ram: Usage { free, total: base },
        ram_available: mem.available,
        ram_anon: mem.anon_pages,
        ram_reclaimable: mem.kreclaimable,
        swap: procfs::swap_usage(&swaps, false),
        zram: procfs::swap_usage(&swaps, true),
        psi,
        commit: None,
        memory_load_percent: None,
        compression: zram::compression_state(),
    })
}

pub fn enrich_processes(procs: &mut [ProcInfo]) {
    for proc in procs {
        if let Some(start) = procfs::read_pid_start_time(proc.pid) {
            proc.start_time = start;
        }
        proc.cgroup = procfs::read_pid_cgroup(proc.pid);
        proc.oom_score = procfs::read_oom_score(proc.pid);
        if proc.rss == 0 {
            if let Some(rss) = procfs::read_pid_rss(proc.pid) {
                proc.rss = rss;
            }
        }
    }
}

pub fn compression_status() -> anyhow::Result<CompressionState> {
    Ok(zram::compression_state())
}

pub fn compression_enable(
    cfg: &Config,
    opts: &CompressOptions,
) -> anyhow::Result<CompressionState> {
    zram::enable(cfg, opts).map_err(|e| anyhow::anyhow!(e))
}

pub fn compression_disable(cfg: &Config) -> anyhow::Result<CompressionState> {
    zram::disable(cfg).map_err(|e| anyhow::anyhow!(e))
}

pub fn clean(opts: &CleanOptions) -> anyhow::Result<CleanReport> {
    let before = procfs::read_meminfo()
        .ok()
        .map(|m| m.available)
        .unwrap_or(0);
    let mut report = CleanReport::default();
    let caches = opts.all || opts.caches || opts.slab;
    if caches {
        let level = if opts.all {
            3
        } else if opts.slab {
            2
        } else {
            1
        };
        if opts.dry_run {
            report
                .operations
                .push(format!("would sync and write {level} to drop_caches"));
        } else {
            if !is_elevated() {
                anyhow::bail!("dropping caches requires root");
            }
            let _ = Command::new("sync").status();
            fs::write("/proc/sys/vm/drop_caches", level.to_string())
                .map_err(|e| anyhow::anyhow!("cannot drop caches: {e}"))?;
            report
                .operations
                .push(format!("dropped caches (level {level})"));
        }
    }
    if opts.all || opts.compact {
        if opts.dry_run {
            report.operations.push("would compact memory".to_string());
        } else {
            if !is_elevated() {
                anyhow::bail!("compacting memory requires root");
            }
            fs::write("/proc/sys/vm/compact_memory", "1")
                .map_err(|e| anyhow::anyhow!("cannot compact memory: {e}"))?;
            report.operations.push("compacted memory".to_string());
        }
    }
    if report.operations.is_empty() {
        report
            .operations
            .push("nothing selected; use --caches/--slab/--all/--compact".to_string());
    }
    if !opts.dry_run {
        if let Ok(after) = procfs::read_meminfo() {
            report.freed_bytes = Some(after.available.saturating_sub(before));
        }
    }
    Ok(report)
}

pub fn trim(proc: &ProcInfo, bytes: u64, dry_run: bool) -> anyhow::Result<ActionReport> {
    let mut report = ActionReport::new("trim", proc.display_name());
    report.pid = Some(proc.pid);
    report.start_time = Some(proc.start_time);
    report.dry_run = dry_run;
    let Some(cgroup) = &proc.cgroup else {
        anyhow::bail!("cgroup v2 path unavailable for pid {}", proc.pid);
    };
    let path = procfs::cgroup_fs_path(cgroup);
    let target = bytes.max(1).min(proc.rss.max(1) / 2).max(1);
    report.cgroup = Some(cgroup.clone());
    if dry_run {
        report
            .details
            .push(format!("would reclaim {target} bytes from {cgroup}"));
        return Ok(report);
    }
    cgroup::reclaim(&path, target).map_err(|e| anyhow::anyhow!("memory.reclaim failed: {e}"))?;
    report.freed_bytes = Some(target);
    report
        .details
        .push(format!("reclaimed up to {target} bytes from {cgroup}"));
    Ok(report)
}

pub fn freeze(proc: &ProcInfo, _tree: bool) -> anyhow::Result<FreezeHandle> {
    if let Some(cgroup) = &proc.cgroup {
        let path = procfs::cgroup_fs_path(cgroup);
        if path.join("cgroup.freeze").exists() {
            cgroup::freeze(&path).map_err(|e| anyhow::anyhow!("cgroup.freeze failed: {e}"))?;
            return Ok(FreezeHandle::Cgroup {
                path: cgroup.clone(),
                pid: Some(proc.pid),
                name: proc.display_name(),
            });
        }
    }
    if procfs::read_pid_start_time(proc.pid) != Some(proc.start_time) {
        anyhow::bail!("pid {} was reused; refusing to freeze", proc.pid);
    }
    unsafe {
        if libc::kill(proc.pid as i32, libc::SIGSTOP) != 0 {
            anyhow::bail!("SIGSTOP failed for pid {}", proc.pid);
        }
    }
    Ok(FreezeHandle::Pid {
        pid: proc.pid,
        start_time: proc.start_time,
        name: proc.display_name(),
    })
}

pub fn reclaim_after_freeze(handle: &FreezeHandle, bytes: u64) -> anyhow::Result<()> {
    if let FreezeHandle::Cgroup { path, .. } = handle {
        let fs_path = procfs::cgroup_fs_path(path);
        cgroup::reclaim(&fs_path, bytes)
            .map_err(|e| anyhow::anyhow!("memory.reclaim after freeze failed: {e}"))?;
    }
    Ok(())
}

pub fn thaw_entry(entry: &crate::model::FrozenEntry) -> anyhow::Result<()> {
    if let Some(cgroup) = &entry.cgroup {
        let path = procfs::cgroup_fs_path(cgroup);
        cgroup::thaw(&path).map_err(|e| anyhow::anyhow!("cgroup.freeze=0 failed: {e}"))?;
        return Ok(());
    }
    if let Some(pid) = entry.pid {
        let alive = procfs::read_pid_start_time(pid) == entry.start_time;
        if alive {
            unsafe {
                if libc::kill(pid as i32, libc::SIGCONT) != 0 {
                    anyhow::bail!("SIGCONT failed for pid {pid}");
                }
            }
        }
    }
    Ok(())
}

struct PidFd(i32);

impl Drop for PidFd {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.0);
        }
    }
}

fn pidfd_open(pid: u32) -> std::io::Result<PidFd> {
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(PidFd(fd as i32))
}

fn pidfd_send(fd: &PidFd, signal: i32) -> std::io::Result<()> {
    let rc = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.0,
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if rc < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn wait_for_exit(fd: &PidFd, timeout_ms: u64) -> bool {
    let mut pfd = libc::pollfd {
        fd: fd.0,
        events: libc::POLLIN,
        revents: 0,
    };
    let timeout = timeout_ms.min(i32::MAX as u64) as i32;
    let rc = unsafe { libc::poll(&mut pfd, 1, timeout) };
    rc > 0
}

pub fn kill_process(
    proc: &ProcInfo,
    signal: KillSignal,
    tree: bool,
    wait_ms: u64,
) -> anyhow::Result<ActionReport> {
    let mut report = ActionReport::new("kill", proc.display_name());
    report.pid = Some(proc.pid);
    report.start_time = Some(proc.start_time);
    if procfs::read_pid_start_time(proc.pid) != Some(proc.start_time) {
        anyhow::bail!("pid {} was reused; refusing to kill", proc.pid);
    }
    if tree {
        if let Some(cgroup) = &proc.cgroup {
            let path = procfs::cgroup_fs_path(cgroup);
            if path.join("cgroup.kill").exists() {
                cgroup::kill(&path).map_err(|e| anyhow::anyhow!("cgroup.kill failed: {e}"))?;
                report.cgroup = Some(cgroup.clone());
                report.details.push("killed cgroup subtree".to_string());
                return Ok(report);
            }
        }
    }
    let fd = pidfd_open(proc.pid).map_err(|e| anyhow::anyhow!("pidfd_open: {e}"))?;
    match signal {
        KillSignal::Kill => {
            pidfd_send(&fd, libc::SIGKILL).map_err(|e| anyhow::anyhow!("SIGKILL: {e}"))?;
            let _ = wait_for_exit(&fd, 2000);
            report.details.push("sent SIGKILL".to_string());
        }
        KillSignal::Term => {
            pidfd_send(&fd, libc::SIGTERM).map_err(|e| anyhow::anyhow!("SIGTERM: {e}"))?;
            if !wait_for_exit(&fd, wait_ms) {
                pidfd_send(&fd, libc::SIGKILL).map_err(|e| anyhow::anyhow!("SIGKILL: {e}"))?;
                let _ = wait_for_exit(&fd, 2000);
                report
                    .details
                    .push("SIGTERM timed out; sent SIGKILL".to_string());
            } else {
                report.details.push("exited after SIGTERM".to_string());
            }
        }
    }
    report.freed_bytes = Some(proc.rss);
    Ok(report)
}

pub fn thaw_all(entries: &[crate::model::FrozenEntry]) -> anyhow::Result<usize> {
    let mut count = 0;
    for entry in entries {
        if thaw_entry(entry).is_ok() {
            count += 1;
        }
    }
    Ok(count)
}

pub fn run_limited(opts: &LimitOptions) -> anyhow::Result<i32> {
    if opts.command.is_empty() {
        anyhow::bail!("no command given");
    }
    let has_limit = opts.memory.is_some() || opts.cpu_percent.is_some();
    if !has_limit {
        let status = Command::new(&opts.command[0])
            .args(&opts.command[1..])
            .status()
            .map_err(|e| anyhow::anyhow!("cannot run {}: {e}", opts.command[0]))?;
        return Ok(status.code().unwrap_or(1));
    }
    let name = format!("run-{}", std::process::id());
    let path = cgroup::create_limit_cgroup(&name, opts.memory, opts.cpu_percent, opts.swap)
        .map_err(|e| anyhow::anyhow!("cannot create cgroup: {e}"))?;
    let mut child = Command::new(&opts.command[0])
        .args(&opts.command[1..])
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot run {}: {e}", opts.command[0]))?;
    cgroup::move_pid(&path, child.id()).map_err(|e| anyhow::anyhow!("cannot move pid: {e}"))?;
    let status = child
        .wait()
        .map_err(|e| anyhow::anyhow!("wait failed: {e}"))?;
    let _ = cgroup::remove_limit_cgroup(&path);
    Ok(status.code().unwrap_or(1))
}

pub fn limit_app(
    app: &str,
    pids: &[u32],
    memory: Option<u64>,
    cpu: Option<u32>,
    swap: Option<u64>,
) -> anyhow::Result<PathBuf> {
    let path = cgroup::create_limit_cgroup(app, memory, cpu, swap)
        .map_err(|e| anyhow::anyhow!("cannot create cgroup: {e}"))?;
    for pid in pids {
        cgroup::move_pid(&path, *pid).map_err(|e| anyhow::anyhow!("cannot move pid {pid}: {e}"))?;
    }
    Ok(path)
}

pub fn unlimit_app(app: &str) -> anyhow::Result<()> {
    let path = cgroup::limit_base().join(cgroup::sanitize_name(app));
    if !path.exists() {
        anyhow::bail!("no ramster cgroup for '{app}'");
    }
    cgroup::remove_limit_cgroup(&path).map_err(|e| anyhow::anyhow!("cannot remove cgroup: {e}"))
}

pub fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_linux_elevation_matches_euid() {
        let expected = unsafe { libc::geteuid() == 0 };
        assert_eq!(is_elevated(), expected);
    }

    #[test]
    fn platform_linux_snapshot_is_sane() {
        let snap = snapshot(&Config::default()).unwrap();
        assert!(snap.ram.total > 0);
        assert!(snap.ram.free <= snap.ram.total);
        assert!(snap.ram_available > 0);
        assert!(!snap.compression.detail.is_empty());
    }

    #[test]
    fn platform_linux_current_process_is_enriched() {
        let pid = std::process::id();
        let proc = crate::sys::process_by_pid(pid).unwrap().unwrap();
        assert_eq!(proc.pid, pid);
        assert!(proc.start_time > 0);
        if let Some(cgroup) = proc.cgroup {
            assert!(cgroup.starts_with('/'));
        }
    }

    #[test]
    fn platform_linux_protected_list_covers_desktop() {
        let list = default_protected();
        assert!(list.contains(&"systemd"));
        assert!(list.contains(&"gnome-shell"));
        assert!(list.contains(&"sshd"));
    }
}
