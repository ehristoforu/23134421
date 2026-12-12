use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "ramster",
    version,
    about = "Lightweight cross-platform RAM manager and early-OOM guard",
    disable_help_subcommand = true
)]
pub struct Cli {
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,
    #[arg(long, global = true)]
    pub system: bool,
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long, global = true)]
    pub no_color: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    Status(StatusArgs),
    Top(TopArgs),
    Tui(TuiArgs),
    Tray,
    Clean(CleanArgs),
    Trim(TrimArgs),
    Snooze(TrimArgs),
    Freeze(FreezeArgs),
    Thaw(ThawArgs),
    Kill(KillArgs),
    Auto(GuardArgs),
    Guard(GuardArgs),
    Admit(AdmitArgs),
    Compress {
        #[command(subcommand)]
        command: CompressCmd,
    },
    Config {
        #[command(subcommand)]
        command: ConfigCmd,
    },
    Protect {
        #[command(subcommand)]
        command: ProtectCmd,
    },
    Bloat {
        #[command(subcommand)]
        command: BloatCmd,
    },
    History(HistoryArgs),
    Undo,
    Run(RunArgs),
    Limit(LimitArgs),
    Unlimit(UnlimitArgs),
    Profile {
        #[command(subcommand)]
        command: ProfileCmd,
    },
    Service {
        #[command(subcommand)]
        command: ServiceCmd,
    },
}

impl Command {
    pub fn requires_root(&self) -> bool {
        matches!(
            self,
            Command::Clean(_)
                | Command::Trim(_)
                | Command::Snooze(_)
                | Command::Freeze(_)
                | Command::Thaw(_)
                | Command::Kill(_)
                | Command::Auto(_)
                | Command::Guard(_)
                | Command::Compress { .. }
                | Command::Protect { .. }
                | Command::Bloat { .. }
                | Command::Undo
                | Command::Run(_)
                | Command::Limit(_)
                | Command::Unlimit(_)
                | Command::Profile { .. }
                | Command::Service { .. }
        )
    }
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    #[arg(long)]
    pub watch: bool,
    #[arg(long)]
    pub interval: Option<String>,
}

#[derive(Debug, Args)]
pub struct TuiArgs {
    #[arg(long)]
    pub interval: Option<String>,
}

#[derive(Debug, Args)]
pub struct TopArgs {
    #[arg(long, default_value_t = 15)]
    pub limit: usize,
    #[arg(long, value_enum, default_value = "rss")]
    pub sort: SortBy,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SortBy {
    Rss,
    Growth,
    Cpu,
}

#[derive(Debug, Args, Default)]
pub struct CleanArgs {
    #[arg(long)]
    pub working_sets: bool,
    #[arg(long)]
    pub system_working_sets: bool,
    #[arg(long)]
    pub standby: bool,
    #[arg(long)]
    pub modified: bool,
    #[arg(long)]
    pub file_cache: bool,
    #[arg(long)]
    pub registry: bool,
    #[arg(long)]
    pub combine: bool,
    #[arg(long)]
    pub caches: bool,
    #[arg(long)]
    pub slab: bool,
    #[arg(long)]
    pub all: bool,
    #[arg(long)]
    pub compact: bool,
    #[arg(long)]
    pub yes: bool,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args, Clone)]
pub struct TrimArgs {
    pub target: Option<String>,
    #[arg(long)]
    pub app: Option<String>,
    #[arg(long)]
    pub pid: Option<u32>,
    #[arg(long)]
    pub idle: bool,
    #[arg(long)]
    pub bytes: Option<String>,
    #[arg(long, default_value_t = 0.5)]
    pub fraction: f64,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct FreezeArgs {
    pub target: Option<String>,
    #[arg(long)]
    pub app: Option<String>,
    #[arg(long)]
    pub pid: Option<u32>,
    #[arg(long)]
    pub tree: bool,
    #[arg(long)]
    pub hold: Option<String>,
    #[arg(long)]
    pub reason: Option<String>,
}

#[derive(Debug, Args)]
pub struct ThawArgs {
    pub target: Option<String>,
    #[arg(long)]
    pub all: bool,
}

#[derive(Debug, Args)]
pub struct KillArgs {
    pub target: Option<String>,
    #[arg(long)]
    pub dangerous: bool,
    #[arg(long)]
    pub bloat: bool,
    #[arg(long)]
    pub tree: bool,
    #[arg(long, value_enum, default_value = "term")]
    pub signal: SignalArg,
    #[arg(long)]
    pub top: Option<usize>,
    #[arg(long)]
    pub yes: bool,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SignalArg {
    Term,
    Kill,
}

#[derive(Debug, Args)]
pub struct GuardArgs {
    #[arg(long)]
    pub once: bool,
    #[arg(long)]
    pub dry_run: bool,
    #[arg(long)]
    pub profile: Option<String>,
}

#[derive(Debug, Args)]
pub struct AdmitArgs {
    #[arg(long)]
    pub need: Option<String>,
    #[arg(last = true, allow_hyphen_values = true)]
    pub command: Vec<String>,
}

#[derive(Debug, Subcommand)]
pub enum CompressCmd {
    Status,
    Enable(CompressEnableArgs),
    Disable {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Args)]
pub struct CompressEnableArgs {
    #[arg(long, value_enum, default_value = "auto")]
    pub backend: BackendArg,
    #[arg(long)]
    pub algo: Option<String>,
    #[arg(long)]
    pub size: Option<String>,
    #[arg(long)]
    pub max_pool: Option<u32>,
    #[arg(long)]
    pub persist: bool,
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum BackendArg {
    Auto,
    Zram,
    Zswap,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    Path,
    Show,
    Init,
    Set { key: String, value: String },
    Edit,
}

#[derive(Debug, Subcommand)]
pub enum ProtectCmd {
    List,
    Add { pattern: String },
    Remove { pattern: String },
}

#[derive(Debug, Subcommand)]
pub enum BloatCmd {
    List,
    Freeze {
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    Kill {
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    #[arg(long, default_value_t = 50)]
    pub limit: usize,
    #[arg(long)]
    pub since: Option<String>,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    #[arg(long)]
    pub memory: Option<String>,
    #[arg(long)]
    pub cpu: Option<u32>,
    #[arg(long)]
    pub swap: Option<String>,
    #[arg(last = true, allow_hyphen_values = true)]
    pub command: Vec<String>,
}

#[derive(Debug, Args)]
pub struct LimitArgs {
    pub app: String,
    #[arg(long)]
    pub memory: Option<String>,
    #[arg(long)]
    pub cpu: Option<u32>,
    #[arg(long)]
    pub swap: Option<String>,
    #[arg(long)]
    pub save: bool,
}

#[derive(Debug, Args)]
pub struct UnlimitArgs {
    pub app: String,
}

#[derive(Debug, Subcommand)]
pub enum ProfileCmd {
    List,
    Show {
        name: String,
    },
    Apply {
        name: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ServiceCmd {
    Install,
    Uninstall,
    Start,
    Stop,
    Status,
    #[command(hide = true)]
    Run,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_core_commands() {
        let cli =
            Cli::try_parse_from(["ramster", "status", "--watch", "--interval", "2s"]).unwrap();
        assert!(matches!(cli.command, Command::Status(_)));
        assert!(!cli.json);
        let cli = Cli::try_parse_from(["ramster", "--json", "top", "--limit", "5"]).unwrap();
        assert!(cli.json);
        assert!(matches!(cli.command, Command::Top(_)));
    }

    #[test]
    fn parses_tray_and_tui() {
        assert!(matches!(
            Cli::try_parse_from(["ramster", "tray"]).unwrap().command,
            Command::Tray
        ));
        assert!(matches!(
            Cli::try_parse_from(["ramster", "tui"]).unwrap().command,
            Command::Tui(_)
        ));
    }

    #[test]
    fn root_requirement_is_explicit() {
        let root = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.requires_root();
        assert!(!root(&["ramster", "status"]));
        assert!(!root(&["ramster", "top"]));
        assert!(!root(&["ramster", "tui"]));
        assert!(!root(&["ramster", "tray"]));
        assert!(!root(&["ramster", "config", "show"]));
        assert!(!root(&["ramster", "history"]));
        assert!(root(&["ramster", "clean"]));
        assert!(root(&["ramster", "freeze", "123"]));
        assert!(root(&["ramster", "auto"]));
        assert!(root(&["ramster", "service", "status"]));
        assert!(root(&["ramster", "compress", "status"]));
    }

    #[test]
    fn run_and_admit_keep_arguments_after_separator() {
        let cli = Cli::try_parse_from([
            "ramster", "run", "--memory", "4G", "--", "python3", "-c", "print(1)",
        ])
        .unwrap();
        let Command::Run(args) = cli.command else {
            panic!("expected run");
        };
        assert_eq!(args.memory.as_deref(), Some("4G"));
        assert_eq!(
            args.command,
            vec![
                "python3".to_string(),
                "-c".to_string(),
                "print(1)".to_string()
            ]
        );

        let cli = Cli::try_parse_from(["ramster", "admit", "--need", "2G"]).unwrap();
        let Command::Admit(args) = cli.command else {
            panic!("expected admit");
        };
        assert_eq!(args.need.as_deref(), Some("2G"));
        assert!(args.command.is_empty());
    }

    #[test]
    fn global_config_and_system_are_accepted_anywhere() {
        let cli = Cli::try_parse_from([
            "ramster",
            "status",
            "--system",
            "--config",
            "/tmp/ramster.toml",
        ])
        .unwrap();
        assert!(cli.system);
        assert_eq!(
            cli.config.unwrap(),
            std::path::PathBuf::from("/tmp/ramster.toml")
        );
    }

    #[test]
    fn invalid_input_fails_cleanly() {
        assert!(Cli::try_parse_from(["ramster"]).is_err());
        assert!(Cli::try_parse_from(["ramster", "unknown"]).is_err());
        assert!(Cli::try_parse_from(["ramster", "top", "--sort", "nonsense"]).is_err());
        assert!(Cli::try_parse_from(["ramster", "top", "--limit", "abc"]).is_err());
        assert!(Cli::try_parse_from(["ramster", "freeze", "--pid", "abc"]).is_err());
    }

    #[test]
    fn clean_flags_combine() {
        let cli = Cli::try_parse_from([
            "ramster",
            "clean",
            "--standby",
            "--file-cache",
            "--yes",
            "--dry-run",
        ])
        .unwrap();
        let Command::Clean(args) = cli.command else {
            panic!("expected clean");
        };
        assert!(args.standby && args.file_cache && args.yes && args.dry_run);
    }
}
