use crate::cli::{
    BackendArg, Cli, CompressCmd, CompressEnableArgs, ConfigCmd, LimitArgs, ProfileCmd, RunArgs,
    ServiceCmd, UnlimitArgs,
};
use crate::config::{Config, LimitRule};
use crate::history::FrozenStore;
use crate::model::{ActionKind, CompressOptions, CompressionBackend, FrozenEntry, LimitOptions};
use crate::policy;
use crate::service;
use crate::sys;
use crate::{cmd, output};
use anyhow::{Context, Result};
use std::process::Command;

pub fn config(cli: &Cli, command: &ConfigCmd) -> Result<()> {
    let path = cli
        .config
        .clone()
        .unwrap_or_else(|| Config::default_path(cli.system));
    match command {
        ConfigCmd::Path => println!("{}", path.display()),
        ConfigCmd::Show => {
            let cfg = Config::load(Some(path), cli.system)?;
            println!("{}", toml::to_string_pretty(&cfg)?);
        }
        ConfigCmd::Init => {
            let written = Config::write_default(Some(path), cli.system)?;
            println!("wrote {}", written.display());
        }
        ConfigCmd::Set { key, value } => {
            let mut cfg = Config::load(Some(path.clone()), cli.system)?;
            set_key(&mut cfg, key, value)?;
            cfg.validate()?;
            cfg.save(Some(path), cli.system)?;
            println!("set {key} = {value}");
        }
        ConfigCmd::Edit => {
            let editor = std::env::var("EDITOR")
                .or_else(|_| std::env::var("VISUAL"))
                .unwrap_or_else(|_| {
                    if cfg!(windows) {
                        "notepad".to_string()
                    } else {
                        "vi".to_string()
                    }
                });
            let status = Command::new(editor)
                .arg(&path)
                .status()
                .with_context(|| format!("cannot edit {}", path.display()))?;
            if !status.success() {
                anyhow::bail!("editor exited with {status}");
            }
        }
    }
    Ok(())
}

fn set_key(cfg: &mut Config, key: &str, value: &str) -> Result<()> {
    let f = |v: &str| -> Result<f64> {
        v.parse::<f64>()
            .map_err(|_| anyhow::anyhow!("'{v}' is not a number"))
    };
    let u =
        |v: &str| -> Result<u64> { crate::config::parse_size(v).map_err(|e| anyhow::anyhow!(e)) };
    let b = |v: &str| -> Result<bool> {
        match v.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Ok(true),
            "false" | "0" | "no" => Ok(false),
            _ => Err(anyhow::anyhow!("'{v}' is not a boolean")),
        }
    };
    match key {
        "general.interval_ms" => cfg.general.interval_ms = u(value)?,
        "general.notify" => cfg.general.notify = b(value)?,
        "general.dry_run" => cfg.general.dry_run = b(value)?,
        "ram.warn_min_free_percent" => cfg.ram.warn_min_free_percent = f(value)?,
        "ram.kill_min_free_percent" => cfg.ram.kill_min_free_percent = f(value)?,
        "ram.percent_base" => cfg.ram.percent_base = value.to_string(),
        "ram.reclaimable_as_free_ratio" => cfg.ram.reclaimable_as_free_ratio = f(value)?,
        "ram.commit_warn_percent" => cfg.ram.commit_warn_percent = f(value)?,
        "ram.commit_kill_percent" => cfg.ram.commit_kill_percent = f(value)?,
        "psi.warn_max_percent" => cfg.psi.warn_max_percent = f(value)?,
        "psi.kill_max_percent" => cfg.psi.kill_max_percent = f(value)?,
        "psi.amount_to_free" => cfg.psi.amount_to_free = value.to_string(),
        "actions.freeze_max_apps" => {
            cfg.actions.freeze_max_apps = value
                .parse::<usize>()
                .map_err(|_| anyhow::anyhow!("'{value}' is not a number"))?
        }
        "actions.freeze_hold_secs" => cfg.actions.freeze_hold_secs = u(value)?,
        "actions.min_rss_bytes" => cfg.actions.min_rss_bytes = u(value)?,
        "actions.order" => {
            cfg.actions.order = value
                .split(',')
                .map(|item| match item.trim() {
                    "trim" => Ok(ActionKind::Trim),
                    "freeze" => Ok(ActionKind::Freeze),
                    "kill" => Ok(ActionKind::Kill),
                    other => Err(anyhow::anyhow!("unknown action '{other}'")),
                })
                .collect::<Result<Vec<_>>>()?;
        }
        "actions.protect" => {
            cfg.actions.protect = value
                .split(',')
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect();
        }
        "admit.reserve_percent" => cfg.admit.reserve_percent = f(value)?,
        "admit.reserve_bytes" => cfg.admit.reserve_bytes = u(value)?,
        "admit.deny_psi_some" => cfg.admit.deny_psi_some = f(value)?,
        "admit.deny_commit_percent" => cfg.admit.deny_commit_percent = f(value)?,
        "compression.algo" => cfg.compression.algo = value.to_string(),
        "compression.size_percent" => {
            cfg.compression.size_percent = value
                .parse::<u32>()
                .map_err(|_| anyhow::anyhow!("'{value}' is not a number"))?
        }
        "compression.max_pool_percent" => {
            cfg.compression.max_pool_percent = value
                .parse::<u32>()
                .map_err(|_| anyhow::anyhow!("'{value}' is not a number"))?
        }
        "compression.backend" => cfg.compression.backend = parse_backend(value)?,
        "compression.auto_enable" => cfg.compression.auto_enable = b(value)?,
        other => anyhow::bail!("unsupported config key '{other}'"),
    }
    Ok(())
}

fn parse_backend(value: &str) -> Result<CompressionBackend> {
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(CompressionBackend::Auto),
        "zram" => Ok(CompressionBackend::Zram),
        "zswap" => Ok(CompressionBackend::Zswap),
        _ => anyhow::bail!("unknown compression backend '{value}'"),
    }
}

pub fn compress(cli: &Cli, cfg: &Config, command: &CompressCmd) -> Result<()> {
    let _ = cli;
    match command {
        CompressCmd::Status => {
            let state = sys::compression_status()?;
            print_compression(&state);
        }
        CompressCmd::Enable(args) => {
            if !sys::is_elevated() {
                anyhow::bail!("enabling compression requires root/Administrator");
            }
            let opts = compress_options(cfg, args);
            let state = sys::compression_enable(cfg, &opts)?;
            print_compression(&state);
        }
        CompressCmd::Disable { yes } => {
            if !*yes {
                anyhow::bail!("refusing to disable compression without --yes");
            }
            let state = sys::compression_disable(cfg)?;
            print_compression(&state);
        }
    }
    Ok(())
}

fn compress_options(cfg: &Config, args: &CompressEnableArgs) -> CompressOptions {
    CompressOptions {
        backend: match args.backend {
            BackendArg::Auto => CompressionBackend::Auto,
            BackendArg::Zram => CompressionBackend::Zram,
            BackendArg::Zswap => CompressionBackend::Zswap,
        },
        algo: args
            .algo
            .clone()
            .unwrap_or_else(|| cfg.compression.algo.clone()),
        size: args
            .size
            .clone()
            .unwrap_or_else(|| format!("{}%", cfg.compression.size_percent)),
        max_pool_percent: args.max_pool.unwrap_or(cfg.compression.max_pool_percent),
        persist: args.persist,
        yes: args.yes,
    }
}

fn print_compression(state: &crate::model::CompressionState) {
    println!(
        "{} {}",
        state.backend.as_deref().unwrap_or("none"),
        state.detail
    );
}

pub fn service(cli: &Cli, command: &ServiceCmd) -> Result<()> {
    match command {
        ServiceCmd::Install => service::install(cli.system),
        ServiceCmd::Uninstall => service::uninstall(cli.system),
        ServiceCmd::Start => service::start(cli.system),
        ServiceCmd::Stop => service::stop(cli.system),
        ServiceCmd::Status => service::status(cli.system),
        ServiceCmd::Run => service::run_dispatcher(),
    }
}

pub fn run(cfg: &Config, args: &RunArgs) -> Result<i32> {
    let memory = args
        .memory
        .as_deref()
        .map(crate::config::parse_size)
        .transpose()
        .map_err(|e| anyhow::anyhow!(e))?;
    let swap = args
        .swap
        .as_deref()
        .map(crate::config::parse_size)
        .transpose()
        .map_err(|e| anyhow::anyhow!(e))?;
    let _ = cfg;
    let opts = LimitOptions {
        memory,
        cpu_percent: args.cpu,
        swap,
        command: args.command.clone(),
    };
    sys::run_limited(&opts)
}

pub fn limit(cli: &Cli, cfg: &Config, args: &LimitArgs) -> Result<()> {
    let procs = sys::processes()?;
    let matched = cmd::match_app(&procs, &args.app);
    if matched.is_empty() {
        anyhow::bail!("no processes match {}", args.app);
    }
    let memory = args
        .memory
        .as_deref()
        .map(crate::config::parse_size)
        .transpose()
        .map_err(|e| anyhow::anyhow!(e))?;
    let swap = args
        .swap
        .as_deref()
        .map(crate::config::parse_size)
        .transpose()
        .map_err(|e| anyhow::anyhow!(e))?;
    let pids: Vec<u32> = matched.iter().map(|proc| proc.pid).collect();
    let path = sys::limit_app(&args.app, &pids, memory, args.cpu, swap)?;
    println!("limited {} process(es) in {}", pids.len(), path.display());
    if args.save {
        let mut cfg = cfg.clone();
        cfg.limits.insert(
            args.app.clone(),
            LimitRule {
                memory,
                cpu_percent: args.cpu,
                swap,
            },
        );
        cfg.save(cli.config.clone(), cli.system)?;
        println!("saved limit for {}", args.app);
    }
    Ok(())
}

pub fn unlimit(cli: &Cli, cfg: &Config, args: &UnlimitArgs) -> Result<()> {
    sys::unlimit_app(&args.app)?;
    let mut cfg = cfg.clone();
    if cfg.limits.remove(&args.app).is_some() {
        cfg.save(cli.config.clone(), cli.system)?;
    }
    println!("removed limit for {}", args.app);
    Ok(())
}

pub fn profile(cli: &Cli, cfg: &Config, command: &ProfileCmd) -> Result<()> {
    match command {
        ProfileCmd::List => {
            for name in cfg.profiles.keys() {
                println!("{name}");
            }
        }
        ProfileCmd::Show { name } => {
            let profile = cfg
                .profiles
                .get(name)
                .ok_or_else(|| anyhow::anyhow!("profile '{name}' not found"))?;
            println!("{}", toml::to_string_pretty(profile)?);
        }
        ProfileCmd::Apply { name, yes, dry_run } => apply_profile(cli, cfg, name, *yes, *dry_run)?,
    }
    Ok(())
}

fn apply_profile(_cli: &Cli, cfg: &Config, name: &str, yes: bool, dry_run: bool) -> Result<()> {
    let profile = cfg
        .profiles
        .get(name)
        .ok_or_else(|| anyhow::anyhow!("profile '{name}' not found"))?;
    let Some(action) = profile.action else {
        cfg.clone().apply_profile(name)?;
        println!("profile '{name}' has thresholds only; run `ramster guard --profile {name}`");
        return Ok(());
    };
    if profile.apps.is_empty() {
        anyhow::bail!("profile '{name}' has no apps");
    }
    let procs = sys::processes()?;
    let protect = policy::protect_matcher(cfg)?;
    let mut store = FrozenStore::load(cfg)?;
    for app in &profile.apps {
        for proc in cmd::match_app(&procs, app) {
            if policy::is_protected(&protect, &proc) {
                eprintln!("ramster: skipping protected {}", proc.display_name());
                continue;
            }
            match action {
                ActionKind::Trim => {
                    if let Ok(report) = sys::trim(&proc, proc.rss / 2, dry_run) {
                        output::action_report(&report, false);
                    }
                }
                ActionKind::Freeze => {
                    if dry_run {
                        println!("would freeze {}", proc.display_name());
                    } else if let Ok(handle) = sys::freeze(&proc, false) {
                        let now = policy::now_ms();
                        let (pid, start_time, cgroup) = handle.snapshot();
                        store.add(FrozenEntry {
                            key: handle.key(),
                            pid,
                            start_time,
                            cgroup,
                            name: handle.name().to_string(),
                            frozen_at_ms: now,
                            deadline_ms: None,
                        })?;
                        println!("froze {}", proc.display_name());
                    }
                }
                ActionKind::Kill => {
                    if !yes || dry_run {
                        println!("would kill {} - add --yes", proc.display_name());
                    } else {
                        let report = sys::kill_process(
                            &proc,
                            crate::model::KillSignal::Term,
                            false,
                            cfg.actions.sigterm_wait_ms,
                        )?;
                        output::action_report(&report, false);
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enable_args() -> CompressEnableArgs {
        CompressEnableArgs {
            backend: BackendArg::Auto,
            algo: None,
            size: None,
            max_pool: None,
            persist: false,
            yes: false,
        }
    }

    #[test]
    fn set_key_updates_typed_fields() {
        let mut cfg = Config::default();
        set_key(&mut cfg, "general.notify", "no").unwrap();
        assert!(!cfg.general.notify);
        set_key(&mut cfg, "ram.kill_min_free_percent", "8.5").unwrap();
        assert_eq!(cfg.ram.kill_min_free_percent, 8.5);
        set_key(&mut cfg, "actions.order", "trim,kill").unwrap();
        assert_eq!(cfg.actions.order, vec![ActionKind::Trim, ActionKind::Kill]);
        set_key(&mut cfg, "compression.backend", "ZRAM").unwrap();
        assert_eq!(cfg.compression.backend, CompressionBackend::Zram);
        set_key(&mut cfg, "compression.auto_enable", "1").unwrap();
        assert!(cfg.compression.auto_enable);
        set_key(&mut cfg, "admit.reserve_bytes", "1GB").unwrap();
        assert_eq!(cfg.admit.reserve_bytes, 1024 * 1024 * 1024);
    }

    #[test]
    fn set_key_rejects_invalid_values() {
        let mut cfg = Config::default();
        assert!(set_key(&mut cfg, "general.notify", "maybe").is_err());
        assert!(set_key(&mut cfg, "ram.warn_min_free_percent", "abc").is_err());
        assert!(set_key(&mut cfg, "actions.order", "trim,nuke").is_err());
        assert!(set_key(&mut cfg, "compression.backend", "magic").is_err());
        assert!(set_key(&mut cfg, "unknown.key", "1").is_err());
    }

    #[test]
    fn backend_parser_is_case_insensitive() {
        assert_eq!(parse_backend("AUTO").unwrap(), CompressionBackend::Auto);
        assert_eq!(parse_backend("zswap").unwrap(), CompressionBackend::Zswap);
        assert!(parse_backend("zstd").is_err());
    }

    #[test]
    fn compress_options_inherit_config_defaults() {
        let cfg = Config::default();
        let opts = compress_options(&cfg, &enable_args());
        assert_eq!(opts.backend, CompressionBackend::Auto);
        assert_eq!(opts.algo, cfg.compression.algo);
        assert_eq!(opts.size, format!("{}%", cfg.compression.size_percent));
        assert_eq!(opts.max_pool_percent, cfg.compression.max_pool_percent);
        assert!(!opts.persist && !opts.yes);
    }

    #[test]
    fn compress_options_accept_overrides() {
        let cfg = Config::default();
        let mut args = enable_args();
        args.backend = BackendArg::Zswap;
        args.algo = Some("lz4".to_string());
        args.size = Some("25%".to_string());
        args.max_pool = Some(10);
        args.persist = true;
        args.yes = true;
        let opts = compress_options(&cfg, &args);
        assert_eq!(opts.backend, CompressionBackend::Zswap);
        assert_eq!(opts.algo, "lz4");
        assert_eq!(opts.size, "25%");
        assert_eq!(opts.max_pool_percent, 10);
        assert!(opts.persist && opts.yes);
    }
}
