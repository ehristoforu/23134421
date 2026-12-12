#![cfg(windows)]

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_SUSPEND_RESUME, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    WM_CLOSE,
};

use crate::model::{ActionReport, FreezeHandle, KillSignal, ProcInfo};

use super::ntapi;

pub fn default_protected() -> &'static [&'static str] {
    &[
        "System",
        "Registry",
        "smss.exe",
        "csrss.exe",
        "wininit.exe",
        "services.exe",
        "lsass.exe",
        "svchost.exe",
        "winlogon.exe",
        "dwm.exe",
        "explorer.exe",
        "sihost.exe",
        "taskhostw.exe",
        "RuntimeBroker.exe",
        "StartMenuExperienceHost.exe",
        "MsMpEng.exe",
        "SecurityHealthService.exe",
        "SgrmBroker.exe",
        "audiodg.exe",
        "fontdrvhost.exe",
        "spoolsv.exe",
        "SearchIndexer.exe",
        "dllhost.exe",
        "conhost.exe",
        "ctfmon.exe",
        "taskmgr.exe",
        "SystemSettings.exe",
    ]
}

pub fn default_bloat() -> &'static [&'static str] {
    &[
        "OneDrive.exe",
        "OneDriveSetup.exe",
        "msedge.exe",
        "MicrosoftEdgeUpdate.exe",
        "WidgetService.exe",
        "GameBarPresenceWriter.exe",
        "YourPhone.exe",
        "PhoneExperienceHost.exe",
        "cortana.exe",
        "SearchApp.exe",
        "TextInputHost.exe",
        "Discord.exe",
        "Slack.exe",
        "Steam.exe",
        "EpicGamesLauncher.exe",
        "Spotify.exe",
    ]
}

pub fn foreground_pid() -> Option<u32> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    (pid != 0).then_some(pid)
}

fn open_process(pid: u32, access: u32) -> Result<HANDLE, String> {
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        Err(format!(
            "OpenProcess({pid}) failed: {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(handle)
    }
}

pub fn empty_working_set(pid: u32) -> Result<(), String> {
    let handle = open_process(pid, PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA)?;
    let ok = unsafe { EmptyWorkingSet(handle) } != 0;
    unsafe { CloseHandle(handle) };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "EmptyWorkingSet({pid}) failed: {}",
            std::io::Error::last_os_error()
        ))
    }
}

pub fn freeze(proc: &ProcInfo) -> Result<FreezeHandle, String> {
    let handle = open_process(proc.pid, PROCESS_SUSPEND_RESUME)?;
    let status = ntapi::suspend_process(handle);
    unsafe { CloseHandle(handle) };
    if !ntapi::is_success(status) {
        return Err(format!(
            "NtSuspendProcess({}) failed: {}",
            proc.pid,
            ntapi::status_text(status)
        ));
    }
    Ok(FreezeHandle::Pid {
        pid: proc.pid,
        start_time: proc.start_time,
        name: proc.display_name(),
    })
}

pub fn thaw_entry(entry: &crate::model::FrozenEntry) -> Result<(), String> {
    let Some(pid) = entry.pid else {
        return Ok(());
    };
    let handle = open_process(pid, PROCESS_SUSPEND_RESUME)?;
    let status = ntapi::resume_process(handle);
    unsafe { CloseHandle(handle) };
    if ntapi::is_success(status) {
        Ok(())
    } else {
        Err(format!(
            "NtResumeProcess({pid}) failed: {}",
            ntapi::status_text(status)
        ))
    }
}

unsafe extern "system" fn close_window(hwnd: *mut c_void, lparam: isize) -> i32 {
    let pid = lparam as *mut u32;
    if pid.is_null() {
        return 1;
    }
    let mut win_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid == *pid && IsWindowVisible(hwnd) != 0 {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    1
}

pub fn request_close(pid: u32) {
    let mut target = pid;
    unsafe {
        EnumWindows(Some(close_window), &mut target as *mut u32 as isize);
    }
}

pub fn terminate(pid: u32) -> Result<(), String> {
    let handle = open_process(pid, PROCESS_TERMINATE)?;
    let ok = unsafe { TerminateProcess(handle, 1) } != 0;
    unsafe { CloseHandle(handle) };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "TerminateProcess({pid}) failed: {}",
            std::io::Error::last_os_error()
        ))
    }
}

pub fn kill_process(
    proc: &ProcInfo,
    signal: KillSignal,
    _tree: bool,
    wait_ms: u64,
) -> Result<ActionReport, String> {
    let mut report = ActionReport::new("kill", proc.display_name());
    report.pid = Some(proc.pid);
    report.start_time = Some(proc.start_time);
    match signal {
        KillSignal::Kill => {
            terminate(proc.pid)?;
            report.details.push("terminated".to_string());
        }
        KillSignal::Term => {
            request_close(proc.pid);
            std::thread::sleep(std::time::Duration::from_millis(wait_ms.min(5000)));
            terminate(proc.pid)?;
            report
                .details
                .push("requested window close, then terminated".to_string());
        }
    }
    report.freed_bytes = Some(proc.rss);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_windows_critical_processes_are_protected() {
        let list = default_protected();
        for name in ["lsass.exe", "csrss.exe", "winlogon.exe", "services.exe"] {
            assert!(list.contains(&name), "{name}");
        }
    }

    #[test]
    fn platform_windows_bloat_list_is_conservative() {
        let list = default_bloat();
        assert!(list.contains(&"msedge.exe"));
        assert!(list.contains(&"OneDrive.exe"));
        assert!(!list.contains(&"lsass.exe"));
    }
}
