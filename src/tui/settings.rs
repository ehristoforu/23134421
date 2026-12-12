use crate::config::Config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingId {
    Notify,
    Interval,
    RamWarn,
    RamKill,
    PsiWarn,
    PsiKill,
    FreezeMax,
    FreezeHold,
    AutoCompression,
    CompressionSize,
}

pub const ALL: [SettingId; 10] = [
    SettingId::Notify,
    SettingId::Interval,
    SettingId::RamWarn,
    SettingId::RamKill,
    SettingId::PsiWarn,
    SettingId::PsiKill,
    SettingId::FreezeMax,
    SettingId::FreezeHold,
    SettingId::AutoCompression,
    SettingId::CompressionSize,
];

pub fn label(id: SettingId) -> &'static str {
    match id {
        SettingId::Notify => "Notifications",
        SettingId::Interval => "Refresh interval",
        SettingId::RamWarn => "RAM warn threshold",
        SettingId::RamKill => "RAM kill threshold",
        SettingId::PsiWarn => "PSI warn threshold",
        SettingId::PsiKill => "PSI kill threshold",
        SettingId::FreezeMax => "Max frozen apps",
        SettingId::FreezeHold => "Freeze hold",
        SettingId::AutoCompression => "Auto compression",
        SettingId::CompressionSize => "Zram size",
    }
}

pub fn hint(id: SettingId) -> &'static str {
    if is_bool(id) {
        "Enter toggles"
    } else {
        "left/right adjust"
    }
}

pub fn is_bool(id: SettingId) -> bool {
    matches!(id, SettingId::Notify | SettingId::AutoCompression)
}

pub fn value(cfg: &Config, id: SettingId) -> String {
    match id {
        SettingId::Notify => on_off(cfg.general.notify),
        SettingId::Interval => format!("{} ms", cfg.general.interval_ms),
        SettingId::RamWarn => format!("{:.1}%", cfg.ram.warn_min_free_percent),
        SettingId::RamKill => format!("{:.1}%", cfg.ram.kill_min_free_percent),
        SettingId::PsiWarn => format!("{:.1}%", cfg.psi.warn_max_percent),
        SettingId::PsiKill => format!("{:.1}%", cfg.psi.kill_max_percent),
        SettingId::FreezeMax => format!("{} apps", cfg.actions.freeze_max_apps),
        SettingId::FreezeHold => format!("{} s", cfg.actions.freeze_hold_secs),
        SettingId::AutoCompression => on_off(cfg.compression.auto_enable),
        SettingId::CompressionSize => format!("{}%", cfg.compression.size_percent),
    }
}

pub fn adjust(cfg: &mut Config, id: SettingId, direction: i32) {
    let direction = direction.signum();
    match id {
        SettingId::Notify => cfg.general.notify = direction > 0,
        SettingId::Interval => {
            cfg.general.interval_ms =
                bump_u64(cfg.general.interval_ms, direction, 100, 100, 300_000)
        }
        SettingId::RamWarn => {
            let lower = cfg.ram.kill_min_free_percent + 0.1;
            cfg.ram.warn_min_free_percent =
                bump_f64(cfg.ram.warn_min_free_percent, direction, 1.0, lower, 100.0)
        }
        SettingId::RamKill => {
            let upper = cfg.ram.warn_min_free_percent - 0.1;
            cfg.ram.kill_min_free_percent =
                bump_f64(cfg.ram.kill_min_free_percent, direction, 1.0, 0.0, upper)
        }
        SettingId::PsiWarn => {
            let upper = cfg.psi.kill_max_percent - 0.1;
            cfg.psi.warn_max_percent =
                bump_f64(cfg.psi.warn_max_percent, direction, 5.0, 0.1, upper)
        }
        SettingId::PsiKill => {
            let lower = cfg.psi.warn_max_percent + 0.1;
            cfg.psi.kill_max_percent =
                bump_f64(cfg.psi.kill_max_percent, direction, 5.0, lower, 100.0)
        }
        SettingId::FreezeMax => {
            cfg.actions.freeze_max_apps =
                bump_u64(cfg.actions.freeze_max_apps as u64, direction, 1, 1, 16) as usize
        }
        SettingId::FreezeHold => {
            cfg.actions.freeze_hold_secs =
                bump_u64(cfg.actions.freeze_hold_secs, direction, 5, 1, 3600)
        }
        SettingId::AutoCompression => cfg.compression.auto_enable = direction > 0,
        SettingId::CompressionSize => {
            cfg.compression.size_percent =
                bump_u64(cfg.compression.size_percent as u64, direction, 5, 10, 100) as u32
        }
    }
}

pub fn toggle(cfg: &mut Config, id: SettingId) {
    match id {
        SettingId::Notify => cfg.general.notify = !cfg.general.notify,
        SettingId::AutoCompression => cfg.compression.auto_enable = !cfg.compression.auto_enable,
        _ => adjust(cfg, id, 1),
    }
}

fn on_off(value: bool) -> String {
    if value { "on" } else { "off" }.to_string()
}

fn bump_u64(value: u64, direction: i32, step: u64, min: u64, max: u64) -> u64 {
    let next = if direction >= 0 {
        value.saturating_add(step)
    } else {
        value.saturating_sub(step)
    };
    next.clamp(min, max.max(min))
}

fn bump_f64(value: f64, direction: i32, step: f64, min: f64, max: f64) -> f64 {
    let next = if direction >= 0 {
        value + step
    } else {
        value - step
    };
    next.clamp(min, max.max(min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_render() {
        let cfg = Config::default();
        assert_eq!(value(&cfg, SettingId::Notify), "on");
        assert_eq!(value(&cfg, SettingId::Interval), "1000 ms");
        assert_eq!(value(&cfg, SettingId::RamWarn), "15.0%");
        assert_eq!(value(&cfg, SettingId::CompressionSize), "50%");
    }

    #[test]
    fn toggle_flips_booleans() {
        let mut cfg = Config::default();
        toggle(&mut cfg, SettingId::Notify);
        assert!(!cfg.general.notify);
        toggle(&mut cfg, SettingId::AutoCompression);
        assert!(!cfg.compression.auto_enable);
    }

    #[test]
    fn ram_order_is_preserved_while_adjusting() {
        let mut cfg = Config::default();
        for _ in 0..100 {
            adjust(&mut cfg, SettingId::RamWarn, -1);
        }
        assert!(cfg.ram.warn_min_free_percent > cfg.ram.kill_min_free_percent);
        for _ in 0..100 {
            adjust(&mut cfg, SettingId::RamKill, 1);
        }
        assert!(cfg.ram.kill_min_free_percent < cfg.ram.warn_min_free_percent);
        cfg.validate().unwrap();
    }

    #[test]
    fn psi_order_is_preserved() {
        let mut cfg = Config::default();
        for _ in 0..100 {
            adjust(&mut cfg, SettingId::PsiWarn, 1);
        }
        assert!(cfg.psi.warn_max_percent < cfg.psi.kill_max_percent);
        for _ in 0..100 {
            adjust(&mut cfg, SettingId::PsiKill, -1);
        }
        assert!(cfg.psi.kill_max_percent > cfg.psi.warn_max_percent);
        cfg.validate().unwrap();
    }

    #[test]
    fn numeric_bounds_are_enforced() {
        let mut cfg = Config::default();
        for _ in 0..100 {
            adjust(&mut cfg, SettingId::Interval, -1);
            adjust(&mut cfg, SettingId::FreezeMax, -1);
            adjust(&mut cfg, SettingId::CompressionSize, -1);
        }
        assert_eq!(cfg.general.interval_ms, 100);
        assert_eq!(cfg.actions.freeze_max_apps, 1);
        assert_eq!(cfg.compression.size_percent, 10);
        for _ in 0..3000 {
            adjust(&mut cfg, SettingId::Interval, 1);
            adjust(&mut cfg, SettingId::FreezeMax, 1);
            adjust(&mut cfg, SettingId::CompressionSize, 1);
        }
        assert_eq!(cfg.general.interval_ms, 300_000);
        assert_eq!(cfg.actions.freeze_max_apps, 16);
        assert_eq!(cfg.compression.size_percent, 100);
        cfg.validate().unwrap();
    }
}
