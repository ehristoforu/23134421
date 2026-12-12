#![cfg(windows)]

use std::ffi::c_void;
use std::mem::size_of;
use std::process::Command;
use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_PROCESS_MEMORY,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

use crate::model::LimitOptions;

pub fn run_limited(opts: &LimitOptions) -> anyhow::Result<i32> {
    if opts.command.is_empty() {
        anyhow::bail!("no command given");
    }
    if opts.memory.is_none() && opts.cpu_percent.is_none() {
        let status = Command::new(&opts.command[0])
            .args(&opts.command[1..])
            .status()
            .map_err(|e| anyhow::anyhow!("cannot run {}: {e}", opts.command[0]))?;
        return Ok(status.code().unwrap_or(1));
    }

    let job: HANDLE = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        anyhow::bail!(
            "CreateJobObjectW failed: {}",
            std::io::Error::last_os_error()
        );
    }

    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if let Some(memory) = opts.memory {
        limits.BasicLimitInformation.LimitFlags |=
            JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.ProcessMemoryLimit = memory as usize;
        limits.JobMemoryLimit = memory as usize;
    }
    let ok = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const c_void,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } != 0;
    if !ok {
        unsafe { CloseHandle(job) };
        anyhow::bail!(
            "SetInformationJobObject failed: {}",
            std::io::Error::last_os_error()
        );
    }

    if let Some(percent) = opts.cpu_percent {
        let mut cpu = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
        cpu.ControlFlags =
            JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP;
        unsafe {
            cpu.Anonymous.CpuRate = percent.clamp(1, 100) * 100;
        }
        let ok = unsafe {
            SetInformationJobObject(
                job,
                JobObjectCpuRateControlInformation,
                &cpu as *const _ as *const c_void,
                size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
            )
        } != 0;
        if !ok {
            unsafe { CloseHandle(job) };
            anyhow::bail!(
                "SetInformationJobObject(cpu) failed: {}",
                std::io::Error::last_os_error()
            );
        }
    }

    let mut child = Command::new(&opts.command[0])
        .args(&opts.command[1..])
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot run {}: {e}", opts.command[0]))?;
    let process = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, child.id()) };
    if process.is_null() {
        let _ = child.kill();
        unsafe { CloseHandle(job) };
        anyhow::bail!("OpenProcess failed: {}", std::io::Error::last_os_error());
    }
    let assigned = unsafe { AssignProcessToJobObject(job, process) } != 0;
    unsafe { CloseHandle(process) };
    if !assigned {
        let _ = child.kill();
        unsafe { CloseHandle(job) };
        anyhow::bail!(
            "AssignProcessToJobObject failed: {}",
            std::io::Error::last_os_error()
        );
    }
    let status = child
        .wait()
        .map_err(|e| anyhow::anyhow!("wait failed: {e}"))?;
    unsafe { CloseHandle(job) };
    Ok(status.code().unwrap_or(1))
}

pub fn limit_app(
    _app: &str,
    _pids: &[u32],
    _memory: Option<u64>,
    _cpu: Option<u32>,
    _swap: Option<u64>,
) -> anyhow::Result<std::path::PathBuf> {
    anyhow::bail!("limiting already-running processes is supported on Linux only; use `ramster run` on Windows")
}

pub fn unlimit_app(_app: &str) -> anyhow::Result<()> {
    anyhow::bail!("limiting already-running processes is supported on Linux only")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_windows_run_requires_a_command() {
        let opts = LimitOptions {
            memory: None,
            cpu_percent: None,
            swap: None,
            command: Vec::new(),
        };
        assert!(run_limited(&opts).is_err());
    }

    #[test]
    fn platform_windows_limit_existing_is_rejected() {
        assert!(limit_app("app", &[1], Some(1024), None, None).is_err());
        assert!(unlimit_app("app").is_err());
    }
}
