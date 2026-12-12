use std::fs;
use std::io;
use std::path::PathBuf;

use crate::model::{PsiReading, Usage};

#[derive(Debug, Clone, Copy, Default)]
pub struct MemInfo {
    pub total: u64,
    pub available: u64,
    pub anon_pages: u64,
    pub kreclaimable: u64,
}

pub fn read_meminfo() -> io::Result<MemInfo> {
    let text = fs::read_to_string("/proc/meminfo")?;
    parse_meminfo(&text)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid meminfo"))
}

pub fn parse_meminfo(text: &str) -> Option<MemInfo> {
    let mut info = MemInfo::default();
    let mut seen_total = false;
    for line in text.lines() {
        let (key, rest) = line.split_once(':')?;
        let kb = rest
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())?;
        let bytes = kb.saturating_mul(1024);
        match key {
            "MemTotal" => {
                info.total = bytes;
                seen_total = true;
            }
            "MemAvailable" => info.available = bytes,
            "AnonPages" => info.anon_pages = bytes,
            "KReclaimable" => info.kreclaimable = bytes,
            _ => {}
        }
    }
    seen_total.then_some(info)
}

#[derive(Debug, Clone, Default)]
pub struct SwapDev {
    pub filename: String,
    pub total: u64,
    pub used: u64,
    pub priority: i32,
    pub is_zram: bool,
}

pub fn read_swaps() -> io::Result<Vec<SwapDev>> {
    let text = fs::read_to_string("/proc/swaps")?;
    Ok(parse_swaps(&text))
}

pub fn parse_swaps(text: &str) -> Vec<SwapDev> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 5 {
            continue;
        }
        let Some(total_kb) = fields[2].parse::<u64>().ok() else {
            continue;
        };
        let Some(used_kb) = fields[3].parse::<u64>().ok() else {
            continue;
        };
        let priority = fields[4].parse::<i32>().unwrap_or(0);
        let is_zram = fields[0].contains("zram");
        out.push(SwapDev {
            filename: fields[0].to_string(),
            total: total_kb.saturating_mul(1024),
            used: used_kb.saturating_mul(1024),
            priority,
            is_zram,
        });
    }
    out
}

pub fn swap_usage(devs: &[SwapDev], zram_only: bool) -> Option<Usage> {
    let mut total = 0u64;
    let mut used = 0u64;
    for dev in devs {
        if dev.is_zram == zram_only && dev.total > 0 {
            total = total.saturating_add(dev.total);
            used = used.saturating_add(dev.used);
        }
    }
    (total > 0).then_some(Usage {
        free: total.saturating_sub(used),
        total,
    })
}

pub fn read_psi() -> io::Result<PsiReading> {
    let text = fs::read_to_string("/proc/pressure/memory")?;
    parse_psi(&text).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid psi"))
}

pub fn parse_psi(text: &str) -> Option<PsiReading> {
    let mut out = PsiReading::default();
    let mut seen = false;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let kind = fields.next()?;
        let mut avg10 = None;
        let mut total = None;
        for field in fields {
            if let Some(v) = field.strip_prefix("avg10=") {
                avg10 = v.parse::<f64>().ok();
            } else if let Some(v) = field.strip_prefix("total=") {
                total = v.parse::<u64>().ok();
            }
        }
        let avg10 = avg10?;
        let total = total.unwrap_or(0);
        match kind {
            "some" => {
                out.some_avg10 = avg10;
                out.some_total = total;
                seen = true;
            }
            "full" => {
                out.full_avg10 = avg10;
                out.full_total = total;
                seen = true;
            }
            _ => {}
        }
    }
    seen.then_some(out)
}

pub fn read_pid_start_time(pid: u32) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_stat_start_time(&text)
}

pub fn parse_stat_start_time(text: &str) -> Option<u64> {
    let close = text.rfind(')')?;
    let rest = text.get(close + 2..)?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    fields.get(19)?.parse::<u64>().ok()
}

pub fn read_pid_cgroup(pid: u32) -> Option<String> {
    let text = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("0::") {
            return Some(path.trim().to_string());
        }
    }
    None
}

pub fn read_oom_score(pid: u32) -> Option<i64> {
    let text = fs::read_to_string(format!("/proc/{pid}/oom_score")).ok()?;
    text.trim().parse::<i64>().ok()
}

pub fn read_oom_score_adj(pid: u32) -> Option<i64> {
    let text = fs::read_to_string(format!("/proc/{pid}/oom_score_adj")).ok()?;
    text.trim().parse::<i64>().ok()
}

pub fn write_oom_score_adj(pid: u32, value: i64) -> io::Result<()> {
    let value = value.clamp(-1000, 1000);
    fs::write(format!("/proc/{pid}/oom_score_adj"), value.to_string())
}

pub fn read_pid_rss(pid: u32) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return Some(kb.saturating_mul(1024));
        }
    }
    None
}

pub fn cgroup_fs_path(cgroup: &str) -> PathBuf {
    let mut path = PathBuf::from("/sys/fs/cgroup");
    for part in cgroup.trim_start_matches('/').split('/') {
        if !part.is_empty() && part != "." && part != ".." {
            path.push(part);
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_reads_optional_kreclaimable() {
        let text = "MemTotal:       1000 kB\nMemAvailable:    200 kB\nAnonPages:       300 kB\n";
        let info = parse_meminfo(text).unwrap();
        assert_eq!(info.total, 1_024_000);
        assert_eq!(info.available, 204_800);
        assert_eq!(info.anon_pages, 307_200);
        assert_eq!(info.kreclaimable, 0);
    }

    #[test]
    fn swaps_split_zram() {
        let text = "Filename Type Size Used Priority\n/dev/zram0 partition 100 20 100\n/dev/sda2 partition 200 10 -2\n";
        let devs = parse_swaps(text);
        assert_eq!(devs.len(), 2);
        assert!(devs[0].is_zram);
        assert!(!devs[1].is_zram);
    }

    #[test]
    fn psi_reads_both_signals() {
        let text = "some avg10=1.50 avg60=0.00 avg300=0.00 total=12\nfull avg10=0.25 avg60=0.00 avg300=0.00 total=3\n";
        let psi = parse_psi(text).unwrap();
        assert_eq!(psi.some_avg10, 1.5);
        assert_eq!(psi.full_avg10, 0.25);
        assert_eq!(psi.some_total, 12);
    }

    #[test]
    fn stat_start_time_survives_spaces_in_comm() {
        let mut fields = vec!["S"; 20];
        fields[0] = "S";
        fields[19] = "4242";
        let text = format!("1 (name with space) {}", fields.join(" "));
        assert_eq!(parse_stat_start_time(&text), Some(4242));
    }
}

#[cfg(test)]
mod extended_tests {
    use super::*;

    #[test]
    fn meminfo_requires_total() {
        assert!(parse_meminfo("MemAvailable: 100 kB\n").is_none());
        assert!(parse_meminfo("MemTotal: not-a-number\n").is_none());
        assert!(parse_meminfo("").is_none());
    }

    #[test]
    fn meminfo_rejects_partial_garbage_lines() {
        assert!(parse_meminfo("MemTotal: 100 kB\nbroken line\n").is_none());
        let text = "MemTotal: 100 kB\nMemAvailable: 25 kB\n";
        let info = parse_meminfo(text).unwrap();
        assert_eq!(info.total, 102_400);
        assert_eq!(info.available, 25_600);
    }

    #[test]
    fn swaps_skip_header_and_bad_rows() {
        let text = "Filename Type Size Used Priority\nbad row\n/dev/sda1 partition 1024 512 -1\n";
        let devs = parse_swaps(text);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].total, 1024 * 1024);
        assert_eq!(devs[0].used, 512 * 1024);
        assert_eq!(devs[0].priority, -1);
    }

    #[test]
    fn usage_is_split_between_zram_and_disk_swap() {
        let text = "Filename Type Size Used Priority\n/dev/zram0 partition 100 20 100\n/dev/sda2 partition 300 30 -2\n";
        let devs = parse_swaps(text);
        let all = swap_usage(&devs, false).unwrap();
        let zram = swap_usage(&devs, true).unwrap();
        assert_eq!(all.total, 400 * 1024);
        assert_eq!(zram.total, 100 * 1024);
        assert_eq!(zram.free, 80 * 1024);
        assert!(swap_usage(&[], false).is_none());
    }

    #[test]
    fn psi_requires_avg10() {
        assert!(parse_psi("some total=10").is_none());
        assert!(parse_psi("garbage avg10=x total=1").is_none());
        let psi = parse_psi("full avg10=2.5 total=7\n").unwrap();
        assert_eq!(psi.full_avg10, 2.5);
        assert_eq!(psi.full_total, 7);
        assert_eq!(psi.some_avg10, 0.0);
    }

    #[test]
    fn stat_parser_handles_truncated_input() {
        assert!(parse_stat_start_time("").is_none());
        assert!(parse_stat_start_time("1 (no close").is_none());
        assert!(parse_stat_start_time("1 (x) S").is_none());
    }

    #[test]
    fn cgroup_path_cannot_escape_the_hierarchy() {
        assert_eq!(
            cgroup_fs_path("/../../etc"),
            PathBuf::from("/sys/fs/cgroup/etc")
        );
        assert_eq!(
            cgroup_fs_path("//a//./b/../c"),
            PathBuf::from("/sys/fs/cgroup/a/b/c")
        );
        assert_eq!(cgroup_fs_path("/"), PathBuf::from("/sys/fs/cgroup"));
    }

    #[test]
    fn live_proc_files_are_readable() {
        let info = read_meminfo().unwrap();
        assert!(info.total > 0);
        assert!(info.available <= info.total);
        assert!(read_pid_start_time(std::process::id()).unwrap() > 0);
        if let Some(cgroup) = read_pid_cgroup(std::process::id()) {
            assert!(cgroup.starts_with('/'));
        }
        assert!(read_pid_rss(std::process::id()).is_some());
    }
}
