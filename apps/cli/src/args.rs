use clap::{Args, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;

#[derive(Debug, Parser)]
#[command(
    name = "portui",
    version,
    about = "Inspect and safely manage local listening ports"
)]
pub struct Cli {
    #[arg(long, value_parser = clap::value_parser!(u64).range(500..=60_000))]
    pub refresh: Option<u64>,
    #[arg(long)]
    pub no_auto_refresh: bool,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    List(ListArgs),
    Inspect(InspectArgs),
    Check(CheckArgs),
    Run(RunArgs),
    Stop(ProcessActionArgs),
    Kill(KillArgs),
    Docker {
        #[command(subcommand)]
        command: DockerCommand,
    },
    Projects,
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    Doctor,
    Completions {
        shell: Shell,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum OutputFormat {
    Table,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SourceFilter {
    Host,
    Docker,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    #[arg(long)]
    pub source: Option<SourceFilter>,
    #[arg(long)]
    pub project: Option<String>,
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
    #[arg(long, conflicts_with = "format")]
    pub json: bool,
    #[arg(long)]
    pub udp: bool,
    #[arg(long)]
    pub all_containers: bool,
}

#[derive(Debug, Args)]
#[command(group(
    clap::ArgGroup::new("target")
        .required(true)
        .args(["port", "pid", "container"])
))]
pub struct InspectArgs {
    pub port: Option<u16>,
    #[arg(long, conflicts_with_all = ["port", "container"])]
    pub pid: Option<u32>,
    #[arg(long, conflicts_with_all = ["port", "pid"])]
    pub container: Option<String>,
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    pub binding: String,
    #[arg(long, value_enum, default_value_t = ProtocolArg::Tcp)]
    pub protocol: ProtocolArg,
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
    #[arg(long, conflicts_with = "format")]
    pub json: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ProtocolArg {
    Tcp,
    Udp,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    #[arg(long, required_unless_present = "bind")]
    pub port: Vec<u16>,
    #[arg(long, required_unless_present = "port")]
    pub bind: Vec<String>,
    #[arg(required = true, trailing_var_arg = true)]
    pub command: Vec<String>,
}

#[derive(Debug, Args)]
pub struct ProcessActionArgs {
    #[arg(long)]
    pub pid: u32,
    #[arg(long)]
    pub yes: bool,
    #[arg(long)]
    pub allow_protected: bool,
}

#[derive(Debug, Args)]
pub struct KillArgs {
    #[command(flatten)]
    pub action: ProcessActionArgs,
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Subcommand)]
pub enum DockerCommand {
    Stop(DockerStopArgs),
}

#[derive(Debug, Args)]
pub struct DockerStopArgs {
    pub container: String,
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    Path,
    Show,
    Validate,
}
