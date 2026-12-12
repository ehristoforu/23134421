use crate::config::{resolve_size, CompressionConfig};
use crate::model::{CompressOptions, CompressionBackend, CompressionState};
use crate::sys::procfs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Default)]
pub struct ZramDev {
    pub name: String,
    pub disksize: u64,
    pub compressor: String,
    pub mem_limit: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompressionRecord {
    pub backend: String,
    pub device: Option<String>,
    pub unit: Option<String>,
}

fn read_raw(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok().map(|v| v.trim().to_string())
}

pub fn zram_devices() -> Vec<ZramDev> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/block") else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("zram") {
            continue;
        }
        let dev = ZramDev {
            disksize: read_raw(entry.path().join("disksize"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            compressor: read_raw(entry.path().join("comp_algorithm")).unwrap_or_default(),
            mem_limit: read_raw(entry.path().join("mem_limit"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            name,
        };
        out.push(dev);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn zswap_enabled() -> bool {
    read_raw("/sys/module/zswap/parameters/enabled")
        .map(|v| v.eq_ignore_ascii_case("y") || v == "1")
        .unwrap_or(false)
}

pub fn zswap_compressor() -> String {
    read_raw("/sys/module/zswap/parameters/compressor").unwrap_or_default()
}

fn swap_uses(device: &str) -> bool {
    procfs::read_swaps()
        .map(|devs| {
            devs.iter()
                .any(|dev| dev.filename == device && dev.total > 0)
        })
        .unwrap_or(false)
}

fn free_zram_device() -> Option<(String, PathBuf)> {
    let find = || {
        zram_devices()
            .into_iter()
            .find(|dev| dev.disksize == 0 && !swap_uses(&format!("/dev/{}", dev.name)))
    };
    if let Some(dev) = find() {
        return Some((
            dev.name.clone(),
            PathBuf::from("/sys/block").join(&dev.name),
        ));
    }
    let _ = fs::write("/sys/class/zram-control/hot_add", "1");
    std::thread::sleep(std::time::Duration::from_millis(200));
    find().map(|dev| {
        (
            dev.name.clone(),
            PathBuf::from("/sys/block").join(&dev.name),
        )
    })
}

fn device_name(path: &str) -> Option<&str> {
    Path::new(path).file_name().and_then(|value| value.to_str())
}

fn valid_device_path(path: &str) -> bool {
    path.strip_prefix("/dev/")
        .map(|name| !name.contains('/') && valid_zram_name(name))
        .unwrap_or(false)
}

fn owns_active(previous: Option<&CompressionRecord>, active: &str) -> bool {
    previous
        .and_then(|record| record.device.as_deref())
        .filter(|path| valid_device_path(path))
        .and_then(device_name)
        .map(|name| name == active)
        .unwrap_or(false)
}

fn valid_algo(algo: &str) -> bool {
    !algo.is_empty()
        && algo.len() <= 32
        && algo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_zram_name(name: &str) -> bool {
    name.strip_prefix("zram")
        .map(|suffix| !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or(false)
}

fn valid_unit_path(path: &str) -> bool {
    let path = Path::new(path);
    path.parent() == Some(Path::new("/etc/systemd/system"))
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.starts_with("ramster-") && name.ends_with(".service"))
            .unwrap_or(false)
}

pub fn compression_state() -> CompressionState {
    let swaps = procfs::read_swaps().unwrap_or_default();
    let zram_usage = procfs::swap_usage(&swaps, true);
    let devices = zram_devices();
    let active_zram = devices.iter().find(|d| d.disksize > 0);
    if let Some(dev) = active_zram {
        let usage = zram_usage
            .map(|u| format!("{:.1} GiB total, {:.1} GiB free", gib(u.total), gib(u.free)))
            .unwrap_or_else(|| "not active as swap".to_string());
        return CompressionState {
            backend: Some("zram".to_string()),
            enabled: true,
            detail: format!(
                "{} {:.1} GiB {} {}",
                dev.name,
                gib(dev.disksize),
                dev.compressor,
                usage
            ),
        };
    }
    if zswap_enabled() {
        return CompressionState {
            backend: Some("zswap".to_string()),
            enabled: true,
            detail: format!(
                "zswap enabled, compressor {}, max_pool_percent {}",
                zswap_compressor(),
                read_raw("/sys/module/zswap/parameters/max_pool_percent").unwrap_or_default()
            ),
        };
    }
    CompressionState {
        backend: None,
        enabled: false,
        detail: "no zram device and zswap disabled".to_string(),
    }
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
    let output = Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("{cmd} {} failed: {err}", args.join(" ")))
    }
}

fn choose_backend(_cfg: &CompressionConfig, requested: CompressionBackend) -> CompressionBackend {
    match requested {
        CompressionBackend::Zram | CompressionBackend::Zswap => requested,
        CompressionBackend::Auto => {
            if zram_devices().iter().any(|d| d.disksize > 0) {
                CompressionBackend::Zram
            } else if zswap_enabled() {
                CompressionBackend::Zswap
            } else {
                let has_disk_swap = procfs::read_swaps()
                    .map(|devs| devs.iter().any(|d| !d.is_zram && d.total > 0))
                    .unwrap_or(false);
                if has_disk_swap {
                    CompressionBackend::Zswap
                } else {
                    CompressionBackend::Zram
                }
            }
        }
    }
}

fn write_record(cfg: &crate::config::Config, record: &CompressionRecord) -> Result<(), String> {
    let path = cfg.compression_state_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(record).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| e.to_string())
}

fn read_record(cfg: &crate::config::Config) -> Option<CompressionRecord> {
    let text = fs::read_to_string(cfg.compression_state_path()).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_zram_unit(size: u64, algo: &str, name: &str) -> Result<PathBuf, String> {
    if !valid_algo(algo) || !valid_zram_name(name) {
        return Err("refusing to write zram unit with unsafe parameters".to_string());
    }
    let unit = PathBuf::from("/etc/systemd/system/ramster-zram.service");
    let script = format!(
        "modprobe zram || true; if [ ! -e /sys/block/{name} ]; then echo 1 > /sys/class/zram-control/hot_add; fi; echo 1 > /sys/block/{name}/reset 2>/dev/null || true; echo {algo} > /sys/block/{name}/comp_algorithm 2>/dev/null || true; echo {size} > /sys/block/{name}/disksize; mkswap /dev/{name}; swapon --priority 100 /dev/{name}"
    );
    let text = format!(
        "[Unit]\nDescription=ramster zram swap\nAfter=local-fs.target\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/bin/sh -c '{script}'\n\n[Install]\nWantedBy=multi-user.target\n"
    );
    fs::write(&unit, text).map_err(|e| e.to_string())?;
    Ok(unit)
}

fn write_zswap_unit(algo: &str, max_pool: u32) -> Result<PathBuf, String> {
    if !valid_algo(algo) {
        return Err("refusing to write zswap unit with an unsafe compressor".to_string());
    }
    let unit = PathBuf::from("/etc/systemd/system/ramster-zswap.service");
    let script = format!(
        "echo 1 > /sys/module/zswap/parameters/enabled; echo {algo} > /sys/module/zswap/parameters/compressor; echo {max_pool} > /sys/module/zswap/parameters/max_pool_percent"
    );
    let text = format!(
        "[Unit]\nDescription=ramster zswap\nAfter=local-fs.target\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/bin/sh -c '{script}'\n\n[Install]\nWantedBy=multi-user.target\n"
    );
    fs::write(&unit, text).map_err(|e| e.to_string())?;
    Ok(unit)
}

fn systemctl(args: &[&str]) {
    let _ = Command::new("systemctl").args(args).output();
}

pub fn enable(
    cfg: &crate::config::Config,
    opts: &CompressOptions,
) -> Result<CompressionState, String> {
    if !valid_algo(&opts.algo) {
        return Err(format!("invalid compressor name '{}'", opts.algo));
    }
    if opts.max_pool_percent > 100 {
        return Err("max_pool_percent must be between 0 and 100".to_string());
    }
    let total = procfs::read_meminfo()
        .map(|m| m.total)
        .map_err(|e| format!("cannot read MemTotal: {e}"))?;
    let backend = choose_backend(&cfg.compression, opts.backend);
    let size = resolve_size(&opts.size, total)?;
    if size == 0 {
        return Err("compression size must be greater than zero".to_string());
    }
    let previous = read_record(cfg);
    let mut record = CompressionRecord {
        backend: String::new(),
        device: None,
        unit: None,
    };
    match backend {
        CompressionBackend::Zram => {
            if let Some(active) = zram_devices().into_iter().find(|dev| dev.disksize > 0) {
                if !owns_active(previous.as_ref(), active.name.as_str()) {
                    eprintln!(
                        "ramster: external zram {} is active; leaving it untouched",
                        active.name
                    );
                    return Ok(compression_state());
                }
            }
            let _ = run("modprobe", &["zram"]);
            let (name, sys_path) = match previous
                .as_ref()
                .and_then(|record| record.device.as_deref())
                .filter(|path| valid_device_path(path))
                .and_then(|device| device_name(device))
                .map(|name| (name.to_string(), PathBuf::from("/sys/block").join(name)))
                .filter(|(_, path)| path.exists())
            {
                Some(device) => device,
                None => free_zram_device()
                    .ok_or_else(|| "cannot create a free zram device".to_string())?,
            };
            let device = format!("/dev/{name}");
            if swap_uses(&device) {
                run("swapoff", &[device.as_str()])?;
            }
            let _ = fs::write(sys_path.join("reset"), "1");
            let _ = fs::write(sys_path.join("comp_algorithm"), &opts.algo);
            if cfg.compression.resident_limit_percent > 0 {
                let limit =
                    total.saturating_mul(cfg.compression.resident_limit_percent as u64) / 100;
                let _ = fs::write(sys_path.join("mem_limit"), limit.to_string());
            }
            fs::write(sys_path.join("disksize"), size.to_string())
                .map_err(|e| format!("cannot set zram disksize: {e}"))?;
            run("mkswap", &[device.as_str()])?;
            run("swapon", &["--priority", "100", device.as_str()])?;
            record.backend = "zram".to_string();
            record.device = Some(device);
            if opts.persist {
                let unit = write_zram_unit(size, &opts.algo, &name)?;
                systemctl(&["daemon-reload"]);
                let _ = Command::new("systemctl")
                    .args(["enable", "ramster-zram.service"])
                    .output();
                record.unit = Some(unit.display().to_string());
            }
        }
        CompressionBackend::Zswap => {
            let external = zswap_enabled()
                && previous
                    .as_ref()
                    .map(|record| record.backend != "zswap")
                    .unwrap_or(true);
            if external {
                eprintln!("ramster: external zswap is active; leaving it untouched");
                return Ok(compression_state());
            }
            fs::write("/sys/module/zswap/parameters/enabled", "1")
                .map_err(|e| format!("cannot enable zswap: {e}"))?;
            let _ = fs::write("/sys/module/zswap/parameters/compressor", &opts.algo);
            let _ = fs::write(
                "/sys/module/zswap/parameters/max_pool_percent",
                opts.max_pool_percent.to_string(),
            );
            record.backend = "zswap".to_string();
            if opts.persist {
                let unit = write_zswap_unit(&opts.algo, opts.max_pool_percent)?;
                systemctl(&["daemon-reload"]);
                let _ = Command::new("systemctl")
                    .args(["enable", "ramster-zswap.service"])
                    .output();
                record.unit = Some(unit.display().to_string());
            }
        }
        CompressionBackend::Auto => unreachable!(),
    }
    write_record(cfg, &record)?;
    Ok(compression_state())
}

pub fn disable(cfg: &crate::config::Config) -> Result<CompressionState, String> {
    let Some(record) = read_record(cfg) else {
        eprintln!("ramster: no ramster-managed compression; external settings left untouched");
        return Ok(compression_state());
    };
    if let Some(unit) = &record.unit {
        if valid_unit_path(unit) {
            if let Some(name) = Path::new(unit).file_name().and_then(|v| v.to_str()) {
                let _ = Command::new("systemctl")
                    .args(["disable", "--now", name])
                    .output();
            }
            let _ = fs::remove_file(unit);
            systemctl(&["daemon-reload"]);
        }
    }
    if let Some(device) = &record.device {
        if valid_device_path(device) {
            if let Some(name) = device_name(device) {
                let _ = run("swapoff", &[device.as_str()]);
                let _ = fs::write(format!("/sys/block/{name}/reset"), "1");
            }
        }
    }
    if record.backend == "zswap" {
        let _ = fs::write("/sys/module/zswap/parameters/enabled", "0");
    }
    let _ = fs::remove_file(cfg.compression_state_path());
    Ok(compression_state())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressor_names_are_whitelisted() {
        assert!(valid_algo("zstd"));
        assert!(valid_algo("lzo-rle"));
        assert!(valid_algo("lz4_compressed"));
        assert!(!valid_algo(""));
        assert!(!valid_algo("zstd; rm -rf /"));
        assert!(!valid_algo("zstd\nreboot"));
        assert!(!valid_algo(&"a".repeat(33)));
    }

    #[test]
    fn zram_device_names_are_strict() {
        assert!(valid_zram_name("zram0"));
        assert!(valid_zram_name("zram15"));
        assert!(!valid_zram_name("zram"));
        assert!(!valid_zram_name("zram1;reboot"));
        assert!(!valid_zram_name("../zram0"));
        assert!(!valid_zram_name("sda"));
    }

    #[test]
    fn unit_paths_are_restricted_to_ramster_units() {
        assert!(valid_unit_path("/etc/systemd/system/ramster-zram.service"));
        assert!(!valid_unit_path("/etc/systemd/system/sshd.service"));
        assert!(!valid_unit_path("/tmp/ramster-zram.service"));
        assert!(!valid_unit_path(
            "/etc/systemd/system/../passwd/ramster-x.service"
        ));
        assert!(!valid_unit_path("/etc/systemd/system/ramster-zram"));
    }

    #[test]
    fn device_name_extracts_only_the_last_component() {
        assert_eq!(device_name("/dev/zram0"), Some("zram0"));
        assert_eq!(device_name("/dev/../../etc/passwd"), Some("passwd"));
        assert_eq!(device_name(""), None);
    }

    #[test]
    fn external_zram_is_never_claimed() {
        assert!(!owns_active(None, "zram0"));
        let foreign = CompressionRecord {
            backend: "zram".to_string(),
            device: Some("/dev/zram1".to_string()),
            unit: None,
        };
        assert!(!owns_active(Some(&foreign), "zram0"));
        assert!(owns_active(Some(&foreign), "zram1"));
        let malicious = CompressionRecord {
            backend: "zram".to_string(),
            device: Some("/dev/../../zram0".to_string()),
            unit: None,
        };
        assert!(!owns_active(Some(&malicious), "zram0"));
        assert!(!valid_device_path("/dev/../../zram0"));
        assert!(!valid_device_path("/tmp/zram0"));
        assert!(valid_device_path("/dev/zram0"));
    }

    #[test]
    fn compression_record_round_trips() {
        let record = CompressionRecord {
            backend: "zram".to_string(),
            device: Some("/dev/zram3".to_string()),
            unit: Some("/etc/systemd/system/ramster-zram.service".to_string()),
        };
        let text = serde_json::to_string(&record).unwrap();
        let parsed: CompressionRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed.backend, "zram");
        assert_eq!(parsed.device.as_deref(), Some("/dev/zram3"));
    }

    #[test]
    fn compression_state_is_total() {
        let state = compression_state();
        assert!(!state.detail.is_empty());
    }

    #[test]
    fn device_listing_is_sorted() {
        let devices = zram_devices();
        assert!(devices.windows(2).all(|pair| pair[0].name <= pair[1].name));
    }
}
