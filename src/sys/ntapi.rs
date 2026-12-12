#![cfg(windows)]

use std::ffi::c_void;
use std::sync::OnceLock;

use windows_sys::core::w;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

type NtSetSystemInformationFn = unsafe extern "system" fn(u32, *mut c_void, u32) -> i32;
type NtProcessFn = unsafe extern "system" fn(HANDLE) -> i32;

pub const SYSTEM_MEMORY_LIST_INFORMATION: u32 = 80;
pub const SYSTEM_FILE_CACHE_INFORMATION_EX: u32 = 81;
pub const SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION: u32 = 130;
pub const SYSTEM_REGISTRY_RECONCILIATION_INFORMATION: u32 = 155;

pub const MEMORY_EMPTY_WORKING_SETS: u32 = 2;
pub const MEMORY_FLUSH_MODIFIED_LIST: u32 = 3;
pub const MEMORY_PURGE_STANDBY_LIST: u32 = 4;
pub const MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST: u32 = 5;

const STATUS_PROCEDURE_NOT_FOUND: i32 = 0xC000_007A_u32 as i32;

struct Api {
    set_system_information: NtSetSystemInformationFn,
    suspend_process: NtProcessFn,
    resume_process: NtProcessFn,
}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn resolve(module: HANDLE, name: &[u8]) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe { GetProcAddress(module, name.as_ptr()) }
}

fn load() -> Option<Api> {
    let module = unsafe { LoadLibraryW(w!("ntdll.dll")) };
    if module.is_null() {
        return None;
    }
    let set = resolve(module, b"NtSetSystemInformation\0")?;
    let suspend = resolve(module, b"NtSuspendProcess\0")?;
    let resume = resolve(module, b"NtResumeProcess\0")?;
    Some(unsafe {
        Api {
            set_system_information: std::mem::transmute(set),
            suspend_process: std::mem::transmute(suspend),
            resume_process: std::mem::transmute(resume),
        }
    })
}

fn api() -> Option<&'static Api> {
    API.get_or_init(load).as_ref()
}

pub fn is_success(status: i32) -> bool {
    status >= 0
}

pub fn status_text(status: i32) -> String {
    format!("NTSTATUS 0x{:08X}", status as u32)
}

pub fn set_system_information(class: u32, buffer: *mut c_void, length: u32) -> i32 {
    match api() {
        Some(api) => unsafe { (api.set_system_information)(class, buffer, length) },
        None => STATUS_PROCEDURE_NOT_FOUND,
    }
}

pub fn suspend_process(handle: HANDLE) -> i32 {
    match api() {
        Some(api) => unsafe { (api.suspend_process)(handle) },
        None => STATUS_PROCEDURE_NOT_FOUND,
    }
}

pub fn resume_process(handle: HANDLE) -> i32 {
    match api() {
        Some(api) => unsafe { (api.resume_process)(handle) },
        None => STATUS_PROCEDURE_NOT_FOUND,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_windows_status_helpers_are_consistent() {
        assert!(is_success(0));
        assert!(is_success(1));
        assert!(!is_success(-1));
        assert!(!is_success(STATUS_PROCEDURE_NOT_FOUND));
        assert_eq!(
            status_text(STATUS_PROCEDURE_NOT_FOUND),
            "NTSTATUS 0xC000007A"
        );
    }

    #[test]
    fn platform_windows_information_classes_match_phnt() {
        assert_eq!(SYSTEM_MEMORY_LIST_INFORMATION, 0x50);
        assert_eq!(SYSTEM_FILE_CACHE_INFORMATION_EX, 0x51);
        assert_eq!(SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION, 0x82);
        assert_eq!(SYSTEM_REGISTRY_RECONCILIATION_INFORMATION, 0x9B);
    }
}
