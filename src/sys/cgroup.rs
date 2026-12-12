use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const CGROUP_ROOT: &str = "/sys/fs/cgroup";

pub fn read_u64(path: &Path) -> io::Result<u64> {
    let text = fs::read_to_string(path)?;
    let value = text.trim();
    if value == "max" {
        return Ok(u64::MAX);
    }
    value
        .parse::<u64>()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_str(path: &Path, value: &str) -> io::Result<()> {
    fs::write(path, value)
}

pub fn cgroup_path_of_pid(pid: u32) -> Option<PathBuf> {
    let cgroup = crate::sys::procfs::read_pid_cgroup(pid)?;
    Some(crate::sys::procfs::cgroup_fs_path(&cgroup))
}

pub fn memory_current(path: &Path) -> Option<u64> {
    read_u64(&path.join("memory.current")).ok()
}

pub fn pids_in_cgroup(path: &Path) -> Vec<u32> {
    fs::read_to_string(path.join("cgroup.procs"))
        .ok()
        .map(|text| {
            text.lines()
                .filter_map(|line| line.trim().parse::<u32>().ok())
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_frozen(path: &Path) -> bool {
    read_u64(&path.join("cgroup.freeze")).ok() == Some(1)
}

pub fn freeze(path: &Path) -> io::Result<()> {
    write_str(&path.join("cgroup.freeze"), "1")
}

pub fn thaw(path: &Path) -> io::Result<()> {
    write_str(&path.join("cgroup.freeze"), "0")
}

pub fn reclaim(path: &Path, bytes: u64) -> io::Result<()> {
    write_str(&path.join("memory.reclaim"), &bytes.max(1).to_string())
}

pub fn cap_high(path: &Path, bytes: u64) -> io::Result<()> {
    write_str(&path.join("memory.high"), &bytes.to_string())
}

pub fn uncap_high(path: &Path) -> io::Result<()> {
    write_str(&path.join("memory.high"), "max")
}

pub fn kill(path: &Path) -> io::Result<()> {
    write_str(&path.join("cgroup.kill"), "1")
}

pub fn current_uid() -> u32 {
    unsafe { libc::getuid() }
}

pub fn limit_base() -> PathBuf {
    let uid = current_uid();
    PathBuf::from(CGROUP_ROOT)
        .join("user.slice")
        .join(format!("user-{uid}.slice"))
        .join(format!("user@{uid}.service"))
        .join("ramster")
}

pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "app".to_string()
    } else {
        cleaned
    }
}

fn enable_controllers(parent: &Path) -> io::Result<()> {
    fs::create_dir_all(parent)?;
    let subtree = parent.join("cgroup.subtree_control");
    if subtree.exists() {
        let _ = fs::write(subtree, "+memory +cpu");
    }
    Ok(())
}

pub fn create_limit_cgroup(
    name: &str,
    memory: Option<u64>,
    cpu_percent: Option<u32>,
    swap: Option<u64>,
) -> io::Result<PathBuf> {
    let base = limit_base();
    let service_dir = base
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(CGROUP_ROOT));
    enable_controllers(&service_dir)?;
    enable_controllers(&base)?;
    let path = base.join(sanitize_name(name));
    fs::create_dir_all(&path)?;
    if let Some(bytes) = memory {
        write_str(&path.join("memory.max"), &bytes.to_string())?;
        let high = bytes.saturating_mul(90) / 100;
        let _ = write_str(&path.join("memory.high"), &high.to_string());
    } else {
        let _ = write_str(&path.join("memory.max"), "max");
    }
    let swap_value = swap.unwrap_or(0);
    let _ = write_str(&path.join("memory.swap.max"), &swap_value.to_string());
    let cpu = match cpu_percent {
        Some(pct) => {
            let pct = pct.clamp(1, 100);
            if pct >= 100 {
                "max 100000".to_string()
            } else {
                format!("{} 100000", pct * 1000)
            }
        }
        None => "max 100000".to_string(),
    };
    let _ = write_str(&path.join("cpu.max"), &cpu);
    Ok(path)
}

pub fn move_pid(path: &Path, pid: u32) -> io::Result<()> {
    write_str(&path.join("cgroup.procs"), &pid.to_string())
}

pub fn remove_limit_cgroup(path: &Path) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new(CGROUP_ROOT));
    for pid in pids_in_cgroup(path) {
        let _ = move_pid(parent, pid);
    }
    fs::remove_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cgroup_names_are_sanitized() {
        assert_eq!(sanitize_name("chrome.exe"), "chrome_exe");
        assert_eq!(sanitize_name("../etc"), "___etc");
        assert_eq!(sanitize_name(""), "app");
    }
}

#[cfg(test)]
mod extended_tests {
    use super::*;
    use std::fs;

    #[test]
    fn sanitize_removes_traversal_and_unicode() {
        assert_eq!(sanitize_name("../../etc/passwd"), "______etc_passwd");
        assert_eq!(sanitize_name("app name"), "app_name");
        assert!(sanitize_name("приложение").chars().all(|c| c == '_'));
        assert_eq!(sanitize_name("--"), "--");
        assert_eq!(sanitize_name(""), "app");
    }

    #[test]
    fn limit_base_is_under_cgroup_root() {
        let base = limit_base();
        assert!(base.starts_with(CGROUP_ROOT));
        assert!(base.ends_with("ramster"));
        assert!(!base.to_string_lossy().contains(".."));
    }

    #[test]
    fn cgroup_io_helpers_fail_closed_on_missing_paths() {
        let missing = Path::new("/definitely/not/a/cgroup");
        assert!(read_u64(&missing.join("memory.current")).is_err());
        assert!(!is_frozen(missing));
        assert!(pids_in_cgroup(missing).is_empty());
    }

    #[test]
    fn read_u64_supports_max_keyword() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("value");
        fs::write(&path, "max\n").unwrap();
        assert_eq!(read_u64(&path).unwrap(), u64::MAX);
        fs::write(&path, "123\n").unwrap();
        assert_eq!(read_u64(&path).unwrap(), 123);
        fs::write(&path, "not-a-number").unwrap();
        assert!(read_u64(&path).is_err());
    }
}
