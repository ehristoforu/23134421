mod analyze;
mod cli;
mod cmd;
mod config;
mod daemon;
mod engine;
mod history;
mod model;
mod notify;
mod output;
mod policy;
mod runtime;
mod service;
mod sys;
mod tray;
mod tui;

use anyhow::Result;
use clap::Parser;
use cli::{Cli, Command, ServiceCmd};
use config::Config;

fn main() {
    let cli = Cli::parse();
    let code = match run(&cli) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("ramster: {error:#}");
            1
        }
    };
    std::process::exit(code);
}

fn run(cli: &Cli) -> Result<i32> {
    if let Some(Command::Config { command }) = &cli.command {
        cmd::manage::config(cli, command)?;
        return Ok(0);
    }
    if let Some(Command::Service {
        command: ServiceCmd::Run,
    }) = &cli.command
    {
        service::run_dispatcher()?;
        return Ok(0);
    }

    if cli
        .command
        .as_ref()
        .map(Command::requires_root)
        .unwrap_or(false)
        && !sys::is_elevated()
    {
        anyhow::bail!(
            "root/Administrator privileges required; run with sudo or from an elevated terminal"
        );
    }

    let cfg = Config::load(cli.config.clone(), cli.system)?;
    match &cli.command {
        None => {
            ensure_background(&cfg, cli);
            tui::run(
                &cfg,
                &cli::TuiArgs { interval: None },
                cli.config.clone(),
                cli.system,
            )?;
        }
        Some(Command::Status(args)) => cmd::observe::status(cli, &cfg, args)?,
        Some(Command::Top(args)) => cmd::observe::top(cli, &cfg, args)?,
        Some(Command::Tui(args)) => {
            if std::env::var("RAMSTER_ATTACHED").as_deref() != Ok("1") {
                ensure_background(&cfg, cli);
            }
            tui::run(&cfg, args, cli.config.clone(), cli.system)?;
        }
        Some(Command::On(args)) => {
            daemon::ensure(&cfg, &cli.config, cli.system)?;
            runtime::set_mode(&cfg, args.mode.mode_name())?;
            println!(
                "ramster: mode {} enabled in background",
                args.mode.mode_name()
            );
        }
        Some(Command::Off) => {
            daemon::ensure(&cfg, &cli.config, cli.system)?;
            runtime::set_mode(&cfg, "off")?;
            println!("ramster: mode off; background tray stays active");
        }
        Some(Command::Daemon) => daemon::run(cfg, cli.config.clone(), cli.system)?,
        Some(Command::Clean(args)) => cmd::act::clean(cli, &cfg, args)?,
        Some(Command::Trim(args)) => cmd::act::trim(cli, &cfg, args)?,
        Some(Command::Snooze(args)) => {
            let mut args = args.clone();
            args.idle = true;
            cmd::act::trim(cli, &cfg, &args)?;
        }
        Some(Command::Freeze(args)) => cmd::act::freeze(cli, &cfg, args)?,
        Some(Command::Thaw(args)) => cmd::act::thaw(cli, &cfg, args)?,
        Some(Command::Kill(args)) => cmd::act::kill(cli, &cfg, args)?,
        Some(Command::Auto(args)) | Some(Command::Guard(args)) => {
            cmd::guard::guard(cli, &cfg, args)?
        }
        Some(Command::Admit(args)) => return cmd::guard::admit(cli, &cfg, args),
        Some(Command::Compress { command }) => cmd::manage::compress(cli, &cfg, command)?,
        Some(Command::Config { .. }) => {}
        Some(Command::Protect { command }) => cmd::act::protect(cli, &cfg, command)?,
        Some(Command::Bloat { command }) => cmd::act::bloat(cli, &cfg, command)?,
        Some(Command::History(args)) => cmd::observe::history(cli, &cfg, args)?,
        Some(Command::Undo) => cmd::act::undo(cli, &cfg)?,
        Some(Command::Run(args)) => return cmd::manage::run(&cfg, args),
        Some(Command::Limit(args)) => cmd::manage::limit(cli, &cfg, args)?,
        Some(Command::Unlimit(args)) => cmd::manage::unlimit(cli, &cfg, args)?,
        Some(Command::Profile { command }) => cmd::manage::profile(cli, &cfg, command)?,
        Some(Command::Service { command }) => cmd::manage::service(cli, command)?,
    }
    Ok(0)
}

fn ensure_background(cfg: &Config, cli: &Cli) {
    if let Err(error) = daemon::ensure(cfg, &cli.config, cli.system) {
        eprintln!("ramster: tray/background unavailable: {error:#}");
    }
}
