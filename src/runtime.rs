use crate::config::Config;
use crate::model::{Snapshot, Verdict};
use crate::policy;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModeDef {
    pub name: String,
    pub label: String,
    pub auto: bool,
    pub sensitivity: f64,
    pub ram_warn: f64,
    pub ram_kill: f64,
    pub psi_warn: f64,
    pub psi_kill: f64,
    pub custom: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Control {
    pub mode: String,
    pub seq: u64,
    pub updated_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RiskProc {
    pub pid: u32,
    pub name: String,
    pub rss: u64,
    pub score: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RuntimeState {
    pub pid: u32,
    pub running: bool,
    pub mode: String,
    pub mode_label: String,
    pub auto: bool,
    pub score: u8,
    pub verdict: String,
    pub recommendations: Vec<String>,
    pub risks: Vec<RiskProc>,
    pub ram_used_percent: f64,
    pub ram_free: u64,
    pub ram_total: u64,
    pub psi: f64,
    pub commit_percent: Option<f64>,
    pub compression: String,
    pub frozen: usize,
    pub updated_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub ts_ms: i64,
    pub kind: String,
    pub message: String,
}

pub fn builtin_modes(cfg: &Config) -> Vec<ModeDef> {
    vec![
        ModeDef {
            name: "auto".to_string(),
            label: "Auto".to_string(),
            auto: true,
            sensitivity: 1.0,
            ram_warn: cfg.ram.warn_min_free_percent,
            ram_kill: cfg.ram.kill_min_free_percent,
            psi_warn: cfg.psi.warn_max_percent,
            psi_kill: cfg.psi.kill_max_percent,
            custom: false,
            note: "analyzer acts automatically".to_string(),
        },
        ModeDef {
            name: "manual".to_string(),
            label: "Manual balanced".to_string(),
            auto: false,
            sensitivity: 1.0,
            ram_warn: cfg.ram.warn_min_free_percent,
            ram_kill: cfg.ram.kill_min_free_percent,
            psi_warn: cfg.psi.warn_max_percent,
            psi_kill: cfg.psi.kill_max_percent,
            custom: false,
            note: "analyze only, you decide".to_string(),
        },
        ModeDef {
            name: "manual-safe".to_string(),
            label: "Manual safe".to_string(),
            auto: false,
            sensitivity: 0.75,
            ram_warn: 20.0,
            ram_kill: 8.0,
            psi_warn: 55.0,
            psi_kill: 80.0,
            custom: false,
            note: "quiet analyzer, fewer alerts".to_string(),
        },
        ModeDef {
            name: "manual-aggressive".to_string(),
            label: "Manual aggressive".to_string(),
            auto: false,
            sensitivity: 1.3,
            ram_warn: 20.0,
            ram_kill: 15.0,
            psi_warn: 30.0,
            psi_kill: 70.0,
            custom: false,
            note: "warns early".to_string(),
        },
        ModeDef {
            name: "manual-gaming".to_string(),
            label: "Manual gaming".to_string(),
            auto: false,
            sensitivity: 1.1,
            ram_warn: 15.0,
            ram_kill: 10.0,
            psi_warn: 35.0,
            psi_kill: 75.0,
            custom: false,
            note: "prioritize foreground responsiveness".to_string(),
        },
        ModeDef {
            name: "manual-server".to_string(),
            label: "Manual server".to_string(),
            auto: false,
            sensitivity: 0.9,
            ram_warn: 10.0,
            ram_kill: 5.0,
            psi_warn: 50.0,
            psi_kill: 80.0,
            custom: false,
            note: "conservative thresholds".to_string(),
        },
    ]
}

pub fn off_mode(cfg: &Config) -> ModeDef {
    ModeDef {
        name: "off".to_string(),
        label: "Off".to_string(),
        auto: false,
        sensitivity: 1.0,
        ram_warn: cfg.ram.warn_min_free_percent,
        ram_kill: cfg.ram.kill_min_free_percent,
        psi_warn: cfg.psi.warn_max_percent,
        psi_kill: cfg.psi.kill_max_percent,
        custom: false,
        note: "monitor only".to_string(),
    }
}

pub fn all_modes(cfg: &Config) -> Vec<ModeDef> {
    let mut modes = builtin_modes(cfg);
    modes.extend(load_custom_modes(cfg));
    modes
}

pub fn find_mode(cfg: &Config, name: &str) -> ModeDef {
    if name == "off" {
        return off_mode(cfg);
    }
    all_modes(cfg)
        .into_iter()
        .find(|mode| mode.name == name)
        .unwrap_or_else(|| {
            all_modes(cfg)
                .into_iter()
                .find(|mode| mode.name == "manual")
                .unwrap_or_else(|| off_mode(cfg))
        })
}

pub fn active_mode(cfg: &Config) -> ModeDef {
    let name = read_control(cfg)
        .map(|control| control.mode)
        .unwrap_or_else(|| "manual".to_string());
    find_mode(cfg, &name)
}

pub fn set_mode(cfg: &Config, name: &str) -> Result<()> {
    if name != "off" && !all_modes(cfg).iter().any(|mode| mode.name == name) {
        anyhow::bail!("unknown mode '{name}'");
    }
    let previous = read_control(cfg).map(|control| control.seq).unwrap_or(0);
    let control = Control {
        mode: name.to_string(),
        seq: previous.saturating_add(1),
        updated_ms: policy::now_ms(),
    };
    write_json(&control_path(cfg), &control)?;
    append_event(&format!("mode:{}", name));
    Ok(())
}

pub fn apply_to_config(mode: &ModeDef, cfg: &mut Config) {
    cfg.ram.warn_min_free_percent = mode.ram_warn;
    cfg.ram.kill_min_free_percent = mode.ram_kill;
    cfg.psi.warn_max_percent = mode.psi_warn;
    cfg.psi.kill_max_percent = mode.psi_kill;
}

pub fn validate_mode(mode: &ModeDef) -> Result<()> {
    if mode.name.trim().is_empty() {
        anyhow::bail!("mode name is empty");
    }
    for (label, value) in [
        ("ram warn", mode.ram_warn),
        ("ram kill", mode.ram_kill),
        ("psi warn", mode.psi_warn),
        ("psi kill", mode.psi_kill),
    ] {
        if !(0.0..=100.0).contains(&value) {
            anyhow::bail!("{label} must be between 0 and 100");
        }
    }
    if mode.ram_warn <= mode.ram_kill {
        anyhow::bail!("ram warn must be above ram kill");
    }
    if mode.psi_warn >= mode.psi_kill {
        anyhow::bail!("psi warn must be below psi kill");
    }
    if !(0.5..=2.0).contains(&mode.sensitivity) {
        anyhow::bail!("sensitivity must be between 0.5 and 2.0");
    }
    Ok(())
}

pub fn save_custom_mode(cfg: &Config, mut mode: ModeDef) -> Result<ModeDef> {
    mode.name = sanitize_name(&mode.name);
    mode.custom = true;
    if builtin_modes(cfg)
        .iter()
        .any(|builtin| builtin.name == mode.name)
    {
        anyhow::bail!("'{}' is a built-in mode name", mode.name);
    }
    validate_mode(&mode)?;
    let mut custom = load_custom_modes(cfg);
    custom.retain(|item| item.name != mode.name);
    custom.push(mode.clone());
    custom.sort_by(|a, b| a.name.cmp(&b.name));
    write_json(&modes_path(cfg), &custom)?;
    Ok(mode)
}

pub fn delete_custom_mode(cfg: &Config, name: &str) -> Result<()> {
    let mut custom = load_custom_modes(cfg);
    custom.retain(|mode| mode.name != name);
    write_json(&modes_path(cfg), &custom)
}

pub fn load_custom_modes(cfg: &Config) -> Vec<ModeDef> {
    fs::read_to_string(modes_path(cfg))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<ModeDef>>(&text).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|mode| validate_mode(mode).is_ok())
        .collect()
}

pub fn read_state(cfg: &Config) -> Option<RuntimeState> {
    fs::read_to_string(state_path(cfg))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

pub fn write_state(cfg: &Config, state: &RuntimeState) -> Result<()> {
    write_json(&state_path(cfg), state)
}

pub fn state_age_ms(state: &RuntimeState) -> i64 {
    policy::now_ms().saturating_sub(state.updated_ms)
}

pub fn append_event(message: &str) -> Result<()> {
    let cfg = Config::default();
    append_event_for(&cfg, "event", message)
}

pub fn append_event_for(cfg: &Config, kind: &str, message: &str) -> Result<()> {
    ensure_dir(cfg)?;
    let event = Event {
        ts_ms: policy::now_ms(),
        kind: kind.to_string(),
        message: message.to_string(),
    };
    use std::io::Write;
    let path = events_path(cfg);
    if fs::metadata(&path)
        .map(|metadata| metadata.len() > 1_048_576)
        .unwrap_or(false)
    {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let tail: Vec<&str> = text.lines().rev().take(500).collect();
        let compact: String = tail.into_iter().rev().collect::<Vec<&str>>().join("\n");
        fs::write(&path, format!("{compact}\n"))?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    writeln!(file, "{}", serde_json::to_string(&event)?)?;
    Ok(())
}

pub fn read_events(cfg: &Config, limit: usize) -> Vec<Event> {
    let Ok(text) = fs::read_to_string(events_path(cfg)) else {
        return Vec::new();
    };
    let mut events: Vec<Event> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    if events.len() > limit {
        events = events.split_off(events.len() - limit);
    }
    events
}

pub fn snapshot_state(
    mode: &ModeDef,
    snapshot: &Snapshot,
    score: u8,
    verdict: Verdict,
    recommendations: Vec<String>,
    risks: Vec<RiskProc>,
    frozen: usize,
) -> RuntimeState {
    RuntimeState {
        pid: std::process::id(),
        running: true,
        mode: mode.name.clone(),
        mode_label: mode.label.clone(),
        auto: mode.auto,
        score,
        verdict: format!("{verdict:?}").to_lowercase(),
        recommendations,
        risks,
        ram_used_percent: snapshot.ram.used_percent(),
        ram_free: snapshot.ram.free,
        ram_total: snapshot.ram.total,
        psi: snapshot.psi.map(|psi| psi.some_avg10).unwrap_or(0.0),
        commit_percent: snapshot.commit.map(|commit| commit.used_percent()),
        compression: snapshot.compression.detail.clone(),
        frozen,
        updated_ms: policy::now_ms(),
    }
}

pub fn sanitize_name(input: &str) -> String {
    let cleaned: String = input
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('-').to_string();
    if cleaned.is_empty() {
        format!("custom-{}", policy::now_ms() / 1000)
    } else {
        cleaned
    }
}

fn control_path(_cfg: &Config) -> PathBuf {
    Config::state_dir().join("control.json")
}

fn state_path(cfg: &Config) -> PathBuf {
    let _ = cfg;
    Config::state_dir().join("runtime.json")
}

fn modes_path(cfg: &Config) -> PathBuf {
    let _ = cfg;
    Config::state_dir().join("modes.json")
}

fn events_path(_cfg: &Config) -> PathBuf {
    Config::state_dir().join("events.jsonl")
}

fn read_control(cfg: &Config) -> Option<Control> {
    fs::read_to_string(control_path(cfg))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

fn write_json<T: Serialize>(path: &PathBuf, value: &T) -> Result<()> {
    let cfg = Config::default();
    ensure_dir(&cfg)?;
    let text = serde_json::to_string_pretty(value)?;
    let temp = path.with_extension("tmp");
    fs::write(&temp, text).with_context(|| format!("cannot write {}", temp.display()))?;
    fs::rename(&temp, path).with_context(|| format!("cannot replace {}", path.display()))?;
    Ok(())
}

fn ensure_dir(_cfg: &Config) -> Result<()> {
    fs::create_dir_all(Config::state_dir())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_modes_are_valid() {
        let cfg = Config::default();
        for mode in builtin_modes(&cfg) {
            validate_mode(&mode).unwrap();
        }
        assert!(builtin_modes(&cfg).iter().any(|mode| mode.auto));
    }

    #[test]
    fn name_sanitizer_is_stable() {
        assert_eq!(sanitize_name("My Mode!"), "my-mode");
        assert!(sanitize_name("  ").starts_with("custom-"));
        assert!(!sanitize_name("../../x").contains('/'));
    }

    #[test]
    fn invalid_modes_are_rejected() {
        let mut mode = builtin_modes(&Config::default()).remove(0);
        mode.ram_warn = 5.0;
        mode.ram_kill = 10.0;
        assert!(validate_mode(&mode).is_err());
        mode.ram_warn = 20.0;
        mode.psi_warn = 90.0;
        mode.psi_kill = 80.0;
        assert!(validate_mode(&mode).is_err());
    }

    #[test]
    fn apply_overrides_thresholds() {
        let mut cfg = Config::default();
        let mode = find_mode(&cfg, "manual-aggressive");
        apply_to_config(&mode, &mut cfg);
        assert_eq!(cfg.ram.kill_min_free_percent, 15.0);
        assert_eq!(cfg.psi.kill_max_percent, 70.0);
    }
}
