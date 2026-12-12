use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Usage {
    pub free: u64,
    pub total: u64,
}

impl Usage {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    pub fn free_percent(&self) -> f64 {
        if self.total == 0 {
            100.0
        } else {
            self.free as f64 * 100.0 / self.total as f64
        }
    }

    pub fn used_percent(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.used() as f64 * 100.0 / self.total as f64
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Ram,
    Swap,
    Zram,
    Psi,
    Commit,
}

impl fmt::Display for Metric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Metric::Ram => "ram",
            Metric::Swap => "swap",
            Metric::Zram => "zram",
            Metric::Psi => "psi",
            Metric::Commit => "commit",
        };
        f.write_str(name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Bytes,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PsiSignal {
    #[default]
    Some,
    Full,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Breach {
    pub metric: Metric,
    pub observed: f64,
    pub threshold: f64,
    pub unit: Unit,
    pub signal: Option<PsiSignal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    #[default]
    Normal,
    Warn,
    Critical,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PsiReading {
    pub some_avg10: f64,
    pub full_avg10: f64,
    pub some_total: u64,
    pub full_total: u64,
}

impl PsiReading {
    pub fn value(&self, signal: PsiSignal) -> f64 {
        match signal {
            PsiSignal::Some => self.some_avg10,
            PsiSignal::Full => self.full_avg10,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CompressionState {
    pub backend: Option<String>,
    pub enabled: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    pub ram: Usage,
    pub ram_available: u64,
    pub ram_anon: u64,
    pub ram_reclaimable: u64,
    pub swap: Option<Usage>,
    pub zram: Option<Usage>,
    pub psi: Option<PsiReading>,
    pub commit: Option<Usage>,
    pub memory_load_percent: Option<f64>,
    pub compression: CompressionState,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub exe: Option<String>,
    pub cmdline: String,
    pub user: Option<String>,
    pub rss: u64,
    pub virtual_mem: u64,
    pub cpu_usage: f32,
    pub start_time: u64,
    pub oom_score: Option<i64>,
    pub cgroup: Option<String>,
    pub status: String,
}

impl ProcInfo {
    pub fn display_name(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        if let Some(exe) = &self.exe {
            return exe.rsplit(['/', '\\']).next().unwrap_or(exe).to_string();
        }
        format!("pid {}", self.pid)
    }

    pub fn exe_name(&self) -> Option<&str> {
        self.exe
            .as_deref()
            .and_then(|p| p.rsplit(['/', '\\']).next())
    }

    pub fn matches_text(&self, needle: &str) -> bool {
        let needle = needle.to_ascii_lowercase();
        self.name.to_ascii_lowercase().contains(&needle)
            || self
                .exe
                .as_deref()
                .map(|v| v.to_ascii_lowercase().contains(&needle))
                .unwrap_or(false)
            || self.cmdline.to_ascii_lowercase().contains(&needle)
    }
}

#[derive(Debug, Clone)]
pub enum Target {
    Pid(u32),
    Name(String),
    App(String),
    Idle,
    All,
    Dangerous,
    Bloat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillSignal {
    Term,
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    #[default]
    Trim,
    Freeze,
    Kill,
}

impl fmt::Display for ActionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            ActionKind::Trim => "trim",
            ActionKind::Freeze => "freeze",
            ActionKind::Kill => "kill",
        };
        f.write_str(name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KillStrategy {
    #[default]
    OomScore,
    Rss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KillUntil {
    #[default]
    KillThreshold,
    WarnThreshold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompressionBackend {
    #[default]
    Auto,
    Zram,
    Zswap,
}

#[derive(Debug, Clone, Default)]
pub struct CleanOptions {
    pub working_sets: bool,
    pub system_working_sets: bool,
    pub standby: bool,
    pub modified: bool,
    pub file_cache: bool,
    pub registry: bool,
    pub combine: bool,
    pub caches: bool,
    pub slab: bool,
    pub all: bool,
    pub compact: bool,
    pub yes: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone)]
pub struct TrimOptions {
    pub bytes: Option<u64>,
    pub fraction: f64,
    pub dry_run: bool,
}

#[derive(Debug, Clone)]
pub struct CompressOptions {
    pub backend: CompressionBackend,
    pub algo: String,
    pub size: String,
    pub max_pool_percent: u32,
    pub persist: bool,
    pub yes: bool,
}

#[derive(Debug, Clone)]
pub struct LimitOptions {
    pub memory: Option<u64>,
    pub cpu_percent: Option<u32>,
    pub swap: Option<u64>,
    pub command: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionReport {
    pub action: String,
    pub target: String,
    pub dry_run: bool,
    pub details: Vec<String>,
    pub freed_bytes: Option<u64>,
    pub pid: Option<u32>,
    pub start_time: Option<u64>,
    pub cgroup: Option<String>,
}

impl ActionReport {
    pub fn new(action: &str, target: impl Into<String>) -> Self {
        Self {
            action: action.to_string(),
            target: target.into(),
            dry_run: false,
            details: Vec::new(),
            freed_bytes: None,
            pid: None,
            start_time: None,
            cgroup: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CleanReport {
    pub operations: Vec<String>,
    pub freed_bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub enum FreezeHandle {
    Cgroup {
        path: String,
        pid: Option<u32>,
        name: String,
    },
    Pid {
        pid: u32,
        start_time: u64,
        name: String,
    },
}

impl FreezeHandle {
    pub fn key(&self) -> String {
        match self {
            FreezeHandle::Cgroup { path, .. } => format!("cg:{path}"),
            FreezeHandle::Pid {
                pid, start_time, ..
            } => format!("pid:{pid}:{start_time}"),
        }
    }

    pub fn snapshot(&self) -> (Option<u32>, Option<u64>, Option<String>) {
        match self {
            FreezeHandle::Cgroup { path, pid, .. } => (*pid, None, Some(path.clone())),
            FreezeHandle::Pid {
                pid, start_time, ..
            } => (Some(*pid), Some(*start_time), None),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            FreezeHandle::Cgroup { name, .. } => name,
            FreezeHandle::Pid { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrozenEntry {
    pub key: String,
    pub pid: Option<u32>,
    pub start_time: Option<u64>,
    pub cgroup: Option<String>,
    pub name: String,
    pub frozen_at_ms: i64,
    pub deadline_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub ts_ms: i64,
    pub action: String,
    pub target: String,
    pub pid: Option<u32>,
    pub start_time: Option<u64>,
    pub cgroup: Option<String>,
    pub result: String,
    pub freed_bytes: Option<u64>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TickReport {
    pub verdict: Verdict,
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GrowthSample {
    pub rss: u64,
    pub at: Option<std::time::Instant>,
    pub growth_bps: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc_info() -> ProcInfo {
        ProcInfo {
            pid: 42,
            ppid: Some(1),
            name: String::new(),
            exe: Some("/opt/My App/binary.exe".to_string()),
            cmdline: "binary --flag".to_string(),
            user: Some("1000".to_string()),
            rss: 1024,
            virtual_mem: 4096,
            cpu_usage: 1.5,
            start_time: 7,
            oom_score: Some(30),
            cgroup: Some("/user.slice/app".to_string()),
            status: "Run".to_string(),
        }
    }

    #[test]
    fn usage_math_is_saturating() {
        let usage = Usage { free: 2, total: 10 };
        assert_eq!(usage.used(), 8);
        assert!((usage.free_percent() - 20.0).abs() < f64::EPSILON);
        assert!((usage.used_percent() - 80.0).abs() < f64::EPSILON);
        assert_eq!(
            Usage {
                free: 20,
                total: 10
            }
            .used(),
            0
        );
        assert_eq!(Usage::default().free_percent(), 100.0);
    }

    #[test]
    fn display_name_falls_back_to_executable() {
        let mut proc = proc_info();
        assert_eq!(proc.display_name(), "binary.exe");
        proc.exe = None;
        assert_eq!(proc.display_name(), "pid 42");
    }

    #[test]
    fn exe_name_splits_both_separators() {
        let mut proc = proc_info();
        assert_eq!(proc.exe_name(), Some("binary.exe"));
        proc.exe = Some(r"C:\Program Files\App\app.exe".to_string());
        assert_eq!(proc.exe_name(), Some("app.exe"));
        proc.exe = None;
        assert_eq!(proc.exe_name(), None);
    }

    #[test]
    fn text_search_is_case_insensitive() {
        let proc = proc_info();
        assert!(proc.matches_text("BINARY"));
        assert!(proc.matches_text("--flag"));
        assert!(!proc.matches_text("firefox"));
    }

    #[test]
    fn freeze_handle_identity_is_stable() {
        let cgroup = FreezeHandle::Cgroup {
            path: "/a/b".to_string(),
            pid: Some(5),
            name: "app".to_string(),
        };
        assert_eq!(cgroup.key(), "cg:/a/b");
        assert_eq!(cgroup.snapshot(), (Some(5), None, Some("/a/b".to_string())));
        let pid = FreezeHandle::Pid {
            pid: 5,
            start_time: 99,
            name: "app".to_string(),
        };
        assert_eq!(pid.key(), "pid:5:99");
        assert_eq!(pid.snapshot(), (Some(5), Some(99), None));
        assert_eq!(pid.name(), "app");
    }

    #[test]
    fn metric_and_action_display() {
        assert_eq!(Metric::Ram.to_string(), "ram");
        assert_eq!(Metric::Commit.to_string(), "commit");
        assert_eq!(ActionKind::Trim.to_string(), "trim");
        assert_eq!(ActionKind::Freeze.to_string(), "freeze");
    }

    #[test]
    fn report_defaults_are_empty() {
        let report = ActionReport::new("trim", "app");
        assert!(report.details.is_empty());
        assert_eq!(report.target, "app");
        assert!(!report.dry_run);
        assert!(CleanReport::default().operations.is_empty());
    }
}
