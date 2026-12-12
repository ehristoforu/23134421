#![cfg(windows)]

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_SUCCESS, HANDLE};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LookupPrivilegeValueW, TokenElevation,
    LUID_AND_ATTRIBUTES, SE_INCREASE_QUOTA_NAME, SE_PRIVILEGE_ENABLED, SE_PROF_SINGLE_PROCESS_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows_sys::Win32::System::Memory::{
    CreateMemoryResourceNotification, LowMemoryResourceNotification,
    MEMORY_RESOURCE_NOTIFICATION_TYPE,
};
use windows_sys::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::ntapi;

#[derive(Debug, Clone, Copy, Default)]
pub struct MemoryInfo {
    pub total_physical: u64,
    pub available_physical: u64,
    pub total_pagefile: u64,
    pub available_pagefile: u64,
    pub memory_load: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PerfInfo {
    pub commit_total: u64,
    pub commit_limit: u64,
    pub physical_total: u64,
    pub physical_available: u64,
    pub page_size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemFileCacheInformation {
    current_size: usize,
    peak_size: usize,
    page_fault_count: u32,
    minimum_working_set: usize,
    maximum_working_set: usize,
    current_size_including_transition_in_pages: usize,
    peak_size_including_transition_in_pages: usize,
    transition_repurpose_count: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MemoryCombineInformationEx {
    event_handle: HANDLE,
    pages_combined: usize,
    flags: u32,
}

pub fn memory_info() -> MemoryInfo {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    if !ok {
        return MemoryInfo::default();
    }
    MemoryInfo {
        total_physical: status.ullTotalPhys,
        available_physical: status.ullAvailPhys,
        total_pagefile: status.ullTotalPageFile,
        available_pagefile: status.ullAvailPageFile,
        memory_load: status.dwMemoryLoad,
    }
}

pub fn perf_info() -> PerfInfo {
    let mut info: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
    info.cb = size_of::<PERFORMANCE_INFORMATION>() as u32;
    let ok =
        unsafe { GetPerformanceInfo(&mut info, size_of::<PERFORMANCE_INFORMATION>() as u32) } != 0;
    if !ok {
        return PerfInfo::default();
    }
    let page = info.PageSize as u64;
    PerfInfo {
        commit_total: info.CommitTotal as u64,
        commit_limit: info.CommitLimit as u64,
        physical_total: info.PhysicalTotal as u64,
        physical_available: info.PhysicalAvailable as u64,
        page_size: page,
    }
}

pub fn enable_privilege(name: windows_sys::core::PCWSTR) -> bool {
    let mut token: HANDLE = ptr::null_mut();
    let opened = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    } != 0;
    if !opened {
        return false;
    }
    let mut luid = unsafe { std::mem::zeroed() };
    let looked = unsafe { LookupPrivilegeValueW(ptr::null(), name, &mut luid) } != 0;
    if !looked {
        unsafe { CloseHandle(token) };
        return false;
    }
    let privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    let adjusted = unsafe {
        AdjustTokenPrivileges(token, 0, &privileges, 0, ptr::null_mut(), ptr::null_mut())
    } != 0;
    let assigned = unsafe { GetLastError() } == ERROR_SUCCESS;
    unsafe { CloseHandle(token) };
    adjusted && assigned
}

pub fn enable_memory_privileges() -> bool {
    enable_privilege(SE_PROF_SINGLE_PROCESS_NAME)
}

pub fn is_elevated() -> bool {
    let mut token: HANDLE = ptr::null_mut();
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } != 0;
    if !opened {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut c_void,
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    } != 0;
    unsafe { CloseHandle(token) };
    ok && elevation.TokenIsElevated != 0
}

fn memory_list(command: u32) -> Result<(), String> {
    if !enable_memory_privileges() {
        return Err(
            "SeProfileSingleProcessPrivilege is not held; run as Administrator".to_string(),
        );
    }
    let mut value = command;
    let status = ntapi::set_system_information(
        ntapi::SYSTEM_MEMORY_LIST_INFORMATION,
        &mut value as *mut u32 as *mut c_void,
        size_of::<u32>() as u32,
    );
    if ntapi::is_success(status) {
        Ok(())
    } else {
        Err(format!(
            "SystemMemoryListInformation failed: {}",
            ntapi::status_text(status)
        ))
    }
}

pub fn empty_working_sets_system() -> Result<(), String> {
    memory_list(ntapi::MEMORY_EMPTY_WORKING_SETS)
}

pub fn flush_modified_list() -> Result<(), String> {
    memory_list(ntapi::MEMORY_FLUSH_MODIFIED_LIST)
}

pub fn purge_standby_list() -> Result<(), String> {
    memory_list(ntapi::MEMORY_PURGE_STANDBY_LIST)
}

pub fn purge_low_priority_standby_list() -> Result<(), String> {
    memory_list(ntapi::MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST)
}

pub fn empty_file_cache() -> Result<(), String> {
    if !enable_privilege(SE_INCREASE_QUOTA_NAME) {
        return Err("SeIncreaseQuotaPrivilege is not held; run as Administrator".to_string());
    }
    let mut info = SystemFileCacheInformation::default();
    info.minimum_working_set = usize::MAX;
    info.maximum_working_set = usize::MAX;
    let status = ntapi::set_system_information(
        ntapi::SYSTEM_FILE_CACHE_INFORMATION_EX,
        &mut info as *mut _ as *mut c_void,
        size_of::<SystemFileCacheInformation>() as u32,
    );
    if ntapi::is_success(status) {
        Ok(())
    } else {
        Err(format!(
            "SystemFileCacheInformationEx failed: {}",
            ntapi::status_text(status)
        ))
    }
}

pub fn flush_registry() -> Result<(), String> {
    if !is_elevated() {
        return Err("registry reconciliation requires Administrator".to_string());
    }
    let status = ntapi::set_system_information(
        ntapi::SYSTEM_REGISTRY_RECONCILIATION_INFORMATION,
        ptr::null_mut(),
        0,
    );
    if ntapi::is_success(status) {
        Ok(())
    } else {
        Err(format!(
            "SystemRegistryReconciliationInformation failed: {}",
            ntapi::status_text(status)
        ))
    }
}

pub fn combine_memory_pages() -> Result<usize, String> {
    let mut info = MemoryCombineInformationEx::default();
    let status = ntapi::set_system_information(
        ntapi::SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION,
        &mut info as *mut _ as *mut c_void,
        size_of::<MemoryCombineInformationEx>() as u32,
    );
    if ntapi::is_success(status) {
        Ok(info.pages_combined)
    } else {
        Err(format!(
            "SystemCombinePhysicalMemoryInformation failed: {}",
            ntapi::status_text(status)
        ))
    }
}

pub fn low_memory_event() -> Option<HANDLE> {
    let kind: MEMORY_RESOURCE_NOTIFICATION_TYPE = LowMemoryResourceNotification;
    let handle = unsafe { CreateMemoryResourceNotification(kind) };
    if handle.is_null() {
        None
    } else {
        Some(handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_windows_memory_snapshot_is_plausible() {
        let memory = memory_info();
        assert!(memory.total_physical > 0);
        assert!(memory.available_physical <= memory.total_physical);
        let perf = perf_info();
        assert!(perf.page_size > 0);
    }
}
