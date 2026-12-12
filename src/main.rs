mod cli;
mod cmd;
mod config;
mod engine;
mod history;
mod model;
mod notify;
mod output;
mod policy;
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
    if let Command::Config { command } = &cli.command {
        cmd::manage::config(cli, command)?;
        return Ok(0);
    }
    if let Command::Service {
        command: ServiceCmd::Run,
    } = &cli.command
    {
        service::run_dispatcher()?;
        return Ok(0);
    }

    if cli.command.requires_root() && !sys::is_elevated() {
        anyhow::bail!(
            "root/Administrator privileges required; run with sudo or from an elevated terminal"
        );
    }

    let cfg = Config::load(cli.config.clone(), cli.system)?;
    match &cli.command {
        Command::Status(args) => cmd::observe::status(cli, &cfg, args)?,
        Command::Top(args) => cmd::observe::top(cli, &cfg, args)?,
        Command::Tui(args) => tui::run(&cfg, args, cli.config.clone(), cli.system)?,
        Command::Tray => tray::run(&cfg)?,
        Command::Clean(args) => cmd::act::clean(cli, &cfg, args)?,
        Command::Trim(args) => cmd::act::trim(cli, &cfg, args)?,
        Command::Snooze(args) => {
            let mut args = args.clone();
            args.idle = true;
            cmd::act::trim(cli, &cfg, &args)?;
        }
        Command::Freeze(args) => cmd::act::freeze(cli, &cfg, args)?,
        Command::Thaw(args) => cmd::act::thaw(cli, &cfg, args)?,
        Command::Kill(args) => cmd::act::kill(cli, &cfg, args)?,
        Command::Auto(args) | Command::Guard(args) => cmd::guard::guard(cli, &cfg, args)?,
        Command::Admit(args) => return cmd::guard::admit(cli, &cfg, args),
        Command::Compress { command } => cmd::manage::compress(cli, &cfg, command)?,
        Command::Config { .. } => {}
        Command::Protect { command } => cmd::act::protect(cli, &cfg, command)?,
        Command::Bloat { command } => cmd::act::bloat(cli, &cfg, command)?,
        Command::History(args) => cmd::observe::history(cli, &cfg, args)?,
        Command::Undo => cmd::act::undo(cli, &cfg)?,
        Command::Run(args) => return cmd::manage::run(&cfg, args),
        Command::Limit(args) => cmd::manage::limit(cli, &cfg, args)?,
        Command::Unlimit(args) => cmd::manage::unlimit(cli, &cfg, args)?,
        Command::Profile { command } => cmd::manage::profile(cli, &cfg, command)?,
        Command::Service { command } => cmd::manage::service(cli, command)?,
    }
    Ok(0)
}
