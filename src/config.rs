use crate::model::{ActionKind, CompressionBackend, KillStrategy, KillUntil};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid TOML in {path}: {source}")]
    Toml {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub general: GeneralConfig,
    pub ram: RamConfig,
    pub swap: PoolConfig,
    pub zram: PoolConfig,
    pub psi: PsiConfig,
    pub actions: ActionsConfig,
    pub cleanup: CleanupConfig,
    pub compression: CompressionConfig,
    pub admit: AdmitConfig,
    pub bloat: BloatConfig,
    pub limits: BTreeMap<String, LimitRule>,
    pub profiles: BTreeMap<String, ProfileConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            general: GeneralConfig::default(),
            ram: RamConfig::default(),
            swap: PoolConfig::swap_default(),
            zram: PoolConfig::zram_default(),
            psi: PsiConfig::default(),
            actions: ActionsConfig::default(),
            cleanup: CleanupConfig::default(),
            compression: CompressionConfig::default(),
            admit: AdmitConfig::default(),
            bloat: BloatConfig::default(),
            limits: BTreeMap::new(),
            profiles: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeneralConfig {
    pub interval_ms: u64,
    pub notify: bool,
    pub dry_run: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            interval_ms: 1000,
            notify: true,
            dry_run: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RamConfig {
    pub warn_min_free_percent: f64,
    pub kill_min_free_percent: f64,
    pub percent_base: String,
    pub reclaimable_as_free_ratio: f64,
    pub commit_warn_percent: f64,
    pub commit_kill_percent: f64,
    pub warn_min_free_bytes: Option<String>,
    pub kill_min_free_bytes: Option<String>,
}

impl Default for RamConfig {
    fn default() -> Self {
        Self {
            warn_min_free_percent: 15.0,
            kill_min_free_percent: 10.0,
            percent_base: "user_mem".to_string(),
            reclaimable_as_free_ratio: 0.25,
            commit_warn_percent: 85.0,
            commit_kill_percent: 92.0,
            warn_min_free_bytes: None,
            kill_min_free_bytes: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PoolConfig {
    pub warn_min_free_percent: f64,
    pub kill_min_free_percent: f64,
    pub warn_min_free_bytes: Option<String>,
    pub kill_min_free_bytes: Option<String>,
    pub warn_independently: bool,
}

impl PoolConfig {
    fn swap_default() -> Self {
        Self {
            warn_min_free_percent: 15.0,
            kill_min_free_percent: 5.0,
            warn_min_free_bytes: None,
            kill_min_free_bytes: None,
            warn_independently: false,
        }
    }

    fn zram_default() -> Self {
        Self {
            warn_min_free_percent: 5.0,
            kill_min_free_percent: 10.0,
            warn_min_free_bytes: None,
            kill_min_free_bytes: None,
            warn_independently: false,
        }
    }
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self::swap_default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PsiConfig {
    pub enabled: bool,
    pub warn_max_percent: f64,
    pub kill_max_percent: f64,
    pub warn_signal: crate::model::PsiSignal,
    pub kill_signal: crate::model::PsiSignal,
    pub amount_to_free: String,
    pub warn_reset_percent: f64,
    pub kill_reset_percent: f64,
    pub kill_cooldown_ms: u64,
    pub check_interval_ms: u64,
}

impl Default for PsiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            warn_max_percent: 40.0,
            kill_max_percent: 85.0,
            warn_signal: crate::model::PsiSignal::Some,
            kill_signal: crate::model::PsiSignal::Some,
            amount_to_free: "1GB".to_string(),
            warn_reset_percent: 20.0,
            kill_reset_percent: 62.5,
            kill_cooldown_ms: 30_000,
            check_interval_ms: 5000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActionsConfig {
    pub order: Vec<ActionKind>,
    pub sigterm_wait_ms: u64,
    pub kill_strategy: KillStrategy,
    pub kill_until: KillUntil,
    pub freeze_max_apps: usize,
    pub freeze_hold_secs: u64,
    pub freeze_calm_secs: u64,
    pub freeze_cooldown_secs: u64,
    pub idle_window_secs: u64,
    pub min_rss_bytes: u64,
    pub kill_targets: Vec<String>,
    pub allow_kill_outside_targets: bool,
    pub protect: Vec<String>,
}

impl Default for ActionsConfig {
    fn default() -> Self {
        Self {
            order: vec![ActionKind::Trim, ActionKind::Freeze, ActionKind::Kill],
            sigterm_wait_ms: 5000,
            kill_strategy: KillStrategy::OomScore,
            kill_until: KillUntil::KillThreshold,
            freeze_max_apps: 3,
            freeze_hold_secs: 5,
            freeze_calm_secs: 30,
            freeze_cooldown_secs: 60,
            idle_window_secs: 300,
            min_rss_bytes: 200 * 1024 * 1024,
            kill_targets: vec!["type=renderer".to_string(), "-contentproc".to_string()],
            allow_kill_outside_targets: false,
            protect: vec![
                "systemd".to_string(),
                "gnome-shell".to_string(),
                "plasmashell".to_string(),
                "kwin".to_string(),
                "explorer.exe".to_string(),
                "dwm.exe".to_string(),
                "csrss.exe".to_string(),
                "winlogon.exe".to_string(),
                "lsass.exe".to_string(),
                "services.exe".to_string(),
                "wininit.exe".to_string(),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CleanupConfig {
    pub drop_caches: bool,
    pub trim_idle: bool,
}

impl Default for CleanupConfig {
    fn default() -> Self {
        Self {
            drop_caches: false,
            trim_idle: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompressionConfig {
    pub backend: CompressionBackend,
    pub algo: String,
    pub size_percent: u32,
    pub max_pool_percent: u32,
    pub resident_limit_percent: u32,
    pub auto_enable: bool,
}

impl Default for CompressionConfig {
    fn default() -> Self {
        Self {
            backend: CompressionBackend::Auto,
            algo: "zstd".to_string(),
            size_percent: 50,
            max_pool_percent: 20,
            resident_limit_percent: 0,
            auto_enable: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdmitConfig {
    pub reserve_percent: f64,
    pub reserve_bytes: u64,
    pub deny_psi_some: f64,
    pub deny_commit_percent: f64,
}

impl Default for AdmitConfig {
    fn default() -> Self {
        Self {
            reserve_percent: 10.0,
            reserve_bytes: 512 * 1024 * 1024,
            deny_psi_some: 20.0,
            deny_commit_percent: 90.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct BloatConfig {
    pub safe_to_kill: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct LimitRule {
    pub memory: Option<u64>,
    pub cpu_percent: Option<u32>,
    pub swap: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ProfileConfig {
    pub ram_kill_min_free_percent: Option<f64>,
    pub psi_kill_max_percent: Option<f64>,
    pub order: Option<Vec<ActionKind>>,
    pub apps: Vec<String>,
    pub action: Option<ActionKind>,
}

impl Config {
    pub fn load(path: Option<PathBuf>, system: bool) -> Result<Self, ConfigError> {
        let path = path.unwrap_or_else(|| Self::default_path(system));
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(&path).map_err(|source| ConfigError::Io {
            path: path.clone(),
            source,
        })?;
        let cfg: Config = toml::from_str(&text).map_err(|source| ConfigError::Toml {
            path: path.clone(),
            source,
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save(&self, path: Option<PathBuf>, system: bool) -> Result<(), ConfigError> {
        let path = path.unwrap_or_else(|| Self::default_path(system));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|e| ConfigError::Invalid(format!("cannot serialize config: {e}")))?;
        fs::write(&path, text).map_err(|source| ConfigError::Io { path, source })
    }

    pub fn write_default(path: Option<PathBuf>, system: bool) -> Result<PathBuf, ConfigError> {
        let path = path.unwrap_or_else(|| Self::default_path(system));
        Self::default().save(Some(path.clone()), system)?;
        Ok(path)
    }

    pub fn default_path(system: bool) -> PathBuf {
        if system {
            return Self::system_path();
        }
        ProjectDirs::from("", "", "ramster")
            .map(|p| p.config_dir().join("config.toml"))
            .unwrap_or_else(|| PathBuf::from("ramster.toml"))
    }

    pub fn system_path() -> PathBuf {
        #[cfg(windows)]
        {
            let base = std::env::var_os("ProgramData")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
            base.join("ramster").join("config.toml")
        }
        #[cfg(unix)]
        {
            PathBuf::from("/etc/ramster/config.toml")
        }
    }

    pub fn state_dir() -> PathBuf {
        #[cfg(windows)]
        {
            if let Some(base) = std::env::var_os("LOCALAPPDATA") {
                return PathBuf::from(base).join("ramster");
            }
        }
        #[cfg(unix)]
        {
            if let Some(base) = std::env::var_os("XDG_STATE_HOME") {
                return PathBuf::from(base).join("ramster");
            }
            if let Some(home) = std::env::var_os("HOME") {
                return PathBuf::from(home).join(".local/state/ramster");
            }
        }
        Self::default_path(false)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn history_path(&self) -> PathBuf {
        Self::state_dir().join("history.jsonl")
    }

    pub fn frozen_path(&self) -> PathBuf {
        Self::state_dir().join("frozen.json")
    }

    pub fn compression_state_path(&self) -> PathBuf {
        Self::state_dir().join("compression.json")
    }

    pub fn apply_profile(&mut self, name: &str) -> Result<(), ConfigError> {
        let profile = self
            .profiles
            .get(name)
            .cloned()
            .ok_or_else(|| ConfigError::Invalid(format!("profile '{name}' not found")))?;
        if let Some(v) = profile.ram_kill_min_free_percent {
            self.ram.kill_min_free_percent = v;
        }
        if let Some(v) = profile.psi_kill_max_percent {
            self.psi.kill_max_percent = v;
        }
        if let Some(v) = profile.order {
            self.actions.order = v;
        }
        self.validate()
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        check_percent("ram.warn_min_free_percent", self.ram.warn_min_free_percent)?;
        check_percent("ram.kill_min_free_percent", self.ram.kill_min_free_percent)?;
        check_percent("ram.commit_warn_percent", self.ram.commit_warn_percent)?;
        check_percent("ram.commit_kill_percent", self.ram.commit_kill_percent)?;
        check_percent(
            "swap.warn_min_free_percent",
            self.swap.warn_min_free_percent,
        )?;
        check_percent(
            "swap.kill_min_free_percent",
            self.swap.kill_min_free_percent,
        )?;
        check_percent(
            "zram.warn_min_free_percent",
            self.zram.warn_min_free_percent,
        )?;
        check_percent(
            "zram.kill_min_free_percent",
            self.zram.kill_min_free_percent,
        )?;
        check_percent("psi.warn_max_percent", self.psi.warn_max_percent)?;
        check_percent("psi.kill_max_percent", self.psi.kill_max_percent)?;
        check_percent("psi.warn_reset_percent", self.psi.warn_reset_percent)?;
        check_percent("psi.kill_reset_percent", self.psi.kill_reset_percent)?;
        check_percent("admit.reserve_percent", self.admit.reserve_percent)?;
        check_percent("admit.deny_psi_some", self.admit.deny_psi_some)?;
        check_percent("admit.deny_commit_percent", self.admit.deny_commit_percent)?;
        if !(0.0..=1.0).contains(&self.ram.reclaimable_as_free_ratio) {
            return Err(ConfigError::Invalid(
                "ram.reclaimable_as_free_ratio must be between 0 and 1".to_string(),
            ));
        }
        if self.ram.warn_min_free_percent <= self.ram.kill_min_free_percent {
            return Err(ConfigError::Invalid(
                "ram.warn_min_free_percent must be above ram.kill_min_free_percent".to_string(),
            ));
        }
        if self.psi.warn_max_percent >= self.psi.kill_max_percent {
            return Err(ConfigError::Invalid(
                "psi.warn_max_percent must be below psi.kill_max_percent".to_string(),
            ));
        }
        if self.psi.warn_reset_percent >= self.psi.warn_max_percent {
            return Err(ConfigError::Invalid(
                "psi.warn_reset_percent must be below psi.warn_max_percent".to_string(),
            ));
        }
        if self.psi.kill_reset_percent >= self.psi.kill_max_percent {
            return Err(ConfigError::Invalid(
                "psi.kill_reset_percent must be below psi.kill_max_percent".to_string(),
            ));
        }
        if !(100..=300_000).contains(&self.general.interval_ms) {
            return Err(ConfigError::Invalid(
                "general.interval_ms must be between 100 and 300000".to_string(),
            ));
        }
        if !(100..=300_000).contains(&self.psi.check_interval_ms) {
            return Err(ConfigError::Invalid(
                "psi.check_interval_ms must be between 100 and 300000".to_string(),
            ));
        }
        if self.compression.size_percent == 0 || self.compression.size_percent > 100 {
            return Err(ConfigError::Invalid(
                "compression.size_percent must be between 1 and 100".to_string(),
            ));
        }
        if self.compression.max_pool_percent > 100 {
            return Err(ConfigError::Invalid(
                "compression.max_pool_percent must be between 0 and 100".to_string(),
            ));
        }
        if self.compression.resident_limit_percent > 100 {
            return Err(ConfigError::Invalid(
                "compression.resident_limit_percent must be between 0 and 100".to_string(),
            ));
        }
        if self.actions.order.is_empty() {
            return Err(ConfigError::Invalid(
                "actions.order must contain at least one action".to_string(),
            ));
        }
        if self.actions.freeze_max_apps == 0 || self.actions.freeze_max_apps > 16 {
            return Err(ConfigError::Invalid(
                "actions.freeze_max_apps must be between 1 and 16".to_string(),
            ));
        }
        if let Some(raw) = &self.ram.warn_min_free_bytes {
            parse_size(raw).map_err(ConfigError::Invalid)?;
        }
        if let Some(raw) = &self.ram.kill_min_free_bytes {
            parse_size(raw).map_err(ConfigError::Invalid)?;
        }
        if let Some(raw) = &self.swap.warn_min_free_bytes {
            parse_size(raw).map_err(ConfigError::Invalid)?;
        }
        if let Some(raw) = &self.swap.kill_min_free_bytes {
            parse_size(raw).map_err(ConfigError::Invalid)?;
        }
        if let Some(raw) = &self.zram.warn_min_free_bytes {
            parse_size(raw).map_err(ConfigError::Invalid)?;
        }
        if let Some(raw) = &self.zram.kill_min_free_bytes {
            parse_size(raw).map_err(ConfigError::Invalid)?;
        }
        parse_size(&self.psi.amount_to_free).map_err(ConfigError::Invalid)?;
        Ok(())
    }
}

fn check_percent(name: &str, value: f64) -> Result<(), ConfigError> {
    if value.is_finite() && (0.0..=100.0).contains(&value) {
        Ok(())
    } else {
        Err(ConfigError::Invalid(format!(
            "{name} must be a percentage between 0 and 100"
        )))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SizeSpec {
    Bytes(u64),
    Percent(f64),
}

pub fn parse_size_spec(input: &str) -> Result<SizeSpec, String> {
    let value = input.trim();
    if let Some(pct) = value.strip_suffix('%') {
        let pct: f64 = pct
            .trim()
            .parse()
            .map_err(|_| format!("invalid percentage '{input}'"))?;
        if !(0.0..=100.0).contains(&pct) || !pct.is_finite() {
            return Err(format!("percentage '{input}' must be between 0 and 100"));
        }
        return Ok(SizeSpec::Percent(pct));
    }
    parse_size(value).map(SizeSpec::Bytes)
}

pub fn parse_size(input: &str) -> Result<u64, String> {
    let value = input.trim();
    if value.is_empty() {
        return Err("empty size".to_string());
    }
    if let Ok(raw) = value.parse::<u64>() {
        return Ok(raw);
    }
    let split = value
        .find(|c: char| c.is_ascii_alphabetic())
        .ok_or_else(|| format!("invalid size '{input}'"))?;
    let number: f64 = value[..split]
        .trim()
        .parse()
        .map_err(|_| format!("invalid size '{input}'"))?;
    if !number.is_finite() || number < 0.0 {
        return Err(format!("invalid size '{input}'"));
    }
    let unit = value[split..].trim().to_ascii_lowercase();
    let multiplier = match unit.as_str() {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return Err(format!("invalid size unit in '{input}'")),
    };
    let bytes = number * multiplier;
    if bytes > u64::MAX as f64 {
        return Err(format!("size '{input}' is too large"));
    }
    Ok(bytes as u64)
}

pub fn resolve_size(input: &str, total: u64) -> Result<u64, String> {
    match parse_size_spec(input)? {
        SizeSpec::Bytes(v) => Ok(v),
        SizeSpec::Percent(p) => Ok((total as f64 * p / 100.0) as u64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_parse() {
        assert_eq!(parse_size("1GB").unwrap(), 1024 * 1024 * 1024);
        assert_eq!(parse_size("500MB").unwrap(), 500 * 1024 * 1024);
        assert_eq!(parse_size("1024").unwrap(), 1024);
        assert_eq!(resolve_size("50%", 1000).unwrap(), 500);
    }

    #[test]
    fn defaults_validate() {
        Config::default().validate().unwrap();
    }
}

#[cfg(test)]
mod extended_tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    #[test]
    fn unknown_keys_are_rejected() {
        let error = toml::from_str::<Config>("[ram]\nunknown_option = 1\n").unwrap_err();
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn invalid_percentages_are_rejected() {
        let mut cfg = Config::default();
        cfg.ram.warn_min_free_percent = 101.0;
        assert!(cfg.validate().is_err());
        cfg = Config::default();
        cfg.ram.warn_min_free_percent = 10.0;
        cfg.ram.kill_min_free_percent = 10.0;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn psi_thresholds_are_ordered() {
        let mut cfg = Config::default();
        cfg.psi.warn_max_percent = 80.0;
        cfg.psi.kill_max_percent = 70.0;
        assert!(cfg.validate().is_err());
        cfg = Config::default();
        cfg.psi.warn_reset_percent = 45.0;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn byte_thresholds_must_parse() {
        let mut cfg = Config::default();
        cfg.ram.kill_min_free_bytes = Some("12 elephants".to_string());
        assert!(cfg.validate().is_err());
        cfg.ram.kill_min_free_bytes = Some("1GB".to_string());
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn size_parser_handles_units_and_bounds() {
        assert_eq!(parse_size("1.5GiB").unwrap(), 1_610_612_736);
        assert_eq!(parse_size(" 4096 kb ").unwrap(), 4_194_304);
        assert!(parse_size("").is_err());
        assert!(parse_size("-1GB").is_err());
        assert!(parse_size("10XB").is_err());
        assert!(parse_size_spec("101%").is_err());
        assert_eq!(parse_size_spec("12.5%").unwrap(), SizeSpec::Percent(12.5));
        assert_eq!(resolve_size("100%", 999).unwrap(), 999);
    }

    #[test]
    fn profile_merges_only_defined_fields() {
        let mut cfg = Config::default();
        cfg.profiles.insert(
            "lean".to_string(),
            ProfileConfig {
                ram_kill_min_free_percent: Some(7.0),
                psi_kill_max_percent: Some(70.0),
                order: Some(vec![ActionKind::Trim, ActionKind::Freeze]),
                apps: vec!["firefox".to_string()],
                action: Some(ActionKind::Freeze),
            },
        );
        let old_warn = cfg.ram.warn_min_free_percent;
        cfg.apply_profile("lean").unwrap();
        assert_eq!(cfg.ram.kill_min_free_percent, 7.0);
        assert_eq!(cfg.ram.warn_min_free_percent, old_warn);
        assert_eq!(cfg.psi.kill_max_percent, 70.0);
        assert_eq!(cfg.actions.order.len(), 2);
        assert!(cfg.apply_profile("missing").is_err());
    }

    #[test]
    fn profile_cannot_break_validation() {
        let mut cfg = Config::default();
        cfg.profiles.insert(
            "bad".to_string(),
            ProfileConfig {
                ram_kill_min_free_percent: Some(90.0),
                ..ProfileConfig::default()
            },
        );
        assert!(cfg.apply_profile("bad").is_err());
    }

    #[test]
    fn load_and_save_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cfg = Config::default();
        cfg.save(Some(path.clone()), false).unwrap();
        let loaded = Config::load(Some(path), false).unwrap();
        assert_eq!(loaded.general.interval_ms, cfg.general.interval_ms);
        assert_eq!(
            loaded.ram.kill_min_free_percent,
            cfg.ram.kill_min_free_percent
        );
    }

    #[test]
    fn malformed_file_reports_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut file = fs::File::create(&path).unwrap();
        writeln!(file, "not = [valid").unwrap();
        let error = Config::load(Some(path.clone()), false).unwrap_err();
        assert!(error.to_string().contains("config.toml"));
    }

    #[test]
    fn missing_file_uses_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::load(Some(dir.path().join("absent.toml")), false).unwrap();
        assert_eq!(cfg.general.interval_ms, 1000);
    }

    #[test]
    fn compression_ranges_are_validated() {
        let mut cfg = Config::default();
        cfg.compression.size_percent = 0;
        assert!(cfg.validate().is_err());
        cfg = Config::default();
        cfg.compression.max_pool_percent = 101;
        assert!(cfg.validate().is_err());
        cfg = Config::default();
        cfg.compression.resident_limit_percent = 101;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn compression_defaults_are_conservative() {
        let cfg = Config::default();
        assert!(cfg.compression.auto_enable);
        assert!((1..=100).contains(&cfg.compression.size_percent));
        assert!(cfg.compression.max_pool_percent <= 100);
    }
}
