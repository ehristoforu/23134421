use crate::model::ProcInfo;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[cfg(target_os = "linux")]
pub mod cgroup;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub mod procfs;
#[cfg(target_os = "linux")]
pub mod zram;

#[cfg(windows)]
pub(crate) mod ntapi;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) mod winjob;
#[cfg(windows)]
pub(crate) mod winmem;
#[cfg(windows)]
pub(crate) mod winproc;

#[cfg(target_os = "linux")]
pub use linux::{
    clean, compression_disable, compression_enable, compression_status, default_bloat,
    default_protected, foreground_pid, freeze, is_elevated, kill_process, limit_app,
    reclaim_after_freeze, run_limited, sleep_ms, snapshot, thaw_entry, trim, unlimit_app,
};

#[cfg(windows)]
pub use windows::{
    clean, compression_disable, compression_enable, compression_status, default_bloat,
    default_protected, foreground_pid, freeze, is_elevated, kill_process, limit_app,
    reclaim_after_freeze, run_limited, sleep_ms, snapshot, thaw_entry, trim, unlimit_app,
};

#[cfg(target_os = "linux")]
fn enrich(procs: &mut [ProcInfo]) {
    linux::enrich_processes(procs);
}

#[cfg(windows)]
fn enrich(procs: &mut [ProcInfo]) {
    windows::enrich_processes(procs);
}

pub fn processes() -> anyhow::Result<Vec<ProcInfo>> {
    let mut system = System::new().map_err(|e| anyhow::anyhow!("sysinfo init failed: {e}"))?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_memory()
            .with_cpu()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_user(UpdateKind::OnlyIfNotSet)
            .without_tasks(),
    );
    let mut out = Vec::with_capacity(system.processes().len());
    for (pid, process) in system.processes() {
        out.push(ProcInfo {
            pid: pid.as_u32(),
            ppid: process.parent().map(|value| value.as_u32()),
            name: process.name().to_string_lossy().into_owned(),
            exe: process
                .exe()
                .map(|value| value.to_string_lossy().into_owned()),
            cmdline: process
                .cmd()
                .iter()
                .map(|value| value.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" "),
            user: process.user_id().map(|value| format!("{value:?}")),
            rss: process.memory(),
            virtual_mem: process.virtual_memory(),
            cpu_usage: process.cpu_usage(),
            start_time: process.start_time(),
            oom_score: None,
            cgroup: None,
            status: format!("{:?}", process.status()),
        });
    }
    enrich(&mut out);
    out.sort_by_key(|p| p.pid);
    Ok(out)
}

pub fn process_by_pid(pid: u32) -> anyhow::Result<Option<ProcInfo>> {
    Ok(processes()?.into_iter().find(|p| p.pid == pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_listing_contains_current_process() {
        let processes = processes().unwrap();
        assert!(!processes.is_empty());
        assert!(processes.iter().any(|proc| proc.pid == std::process::id()));
    }

    #[test]
    fn missing_pid_returns_none() {
        assert!(process_by_pid(u32::MAX - 1).unwrap().is_none());
    }

    #[test]
    fn process_keys_are_sorted() {
        let processes = processes().unwrap();
        assert!(processes.windows(2).all(|pair| pair[0].pid <= pair[1].pid));
    }
}
