use std::{
    io::{self, IsTerminal, Write},
    net::{IpAddr, SocketAddr},
    process::Command as ProcessCommand,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::CommandFactory;
use clap_complete::generate;
use portui_config::{config_path, validate};
use portui_conflict::evaluate;
use portui_core::{
    ConflictVerdict, JsonDocument, NetworkSnapshot, PortBinding, PortSource, TransportProtocol,
};
use portui_project::suggest_address;
use serde_json::json;

use crate::{
    args::{
        CheckArgs, Cli, Command, ConfigCommand, DockerCommand, InspectArgs, KillArgs, ListArgs,
        OutputFormat, ProcessActionArgs, ProtocolArg, RunArgs, SourceFilter,
    },
    runtime::AppRuntime,
};

pub async fn execute(mut cli: Cli) -> Result<i32> {
    let mut config = portui_config::load()?;
    if let Some(refresh) = cli.refresh {
        config.refresh.interval_ms = refresh;
    }
    if match cli.command.as_ref() {
        Some(Command::List(args)) => args.udp,
        Some(Command::Check(args)) => matches!(args.protocol, ProtocolArg::Udp),
        _ => false,
    } {
        config.display.show_udp = true;
    }
    let runtime = Arc::new(AppRuntime::new(config.clone()));
    match cli.command.take() {
        None => {
            let snapshot = runtime.snapshot(false).await.map_err(anyhow::Error::msg)?;
            let interval =
                (!cli.no_auto_refresh).then(|| Duration::from_millis(config.refresh.interval_ms));
            portui_tui::run(runtime, snapshot, interval).await?;
            Ok(0)
        }
        Some(Command::List(args)) => list(&runtime, args).await,
        Some(Command::Inspect(args)) => inspect(&runtime, args).await,
        Some(Command::Check(args)) => check(&runtime, args).await,
        Some(Command::Run(args)) => run_preflight(&runtime, args).await,
        Some(Command::Stop(args)) => process_action(&runtime, args, false).await,
        Some(Command::Kill(args)) => kill(&runtime, args).await,
        Some(Command::Docker { command }) => docker(&runtime, command).await,
        Some(Command::Projects) => {
            for project in config.projects {
                println!("{}\t{}", project.name, project.path.display());
            }
            Ok(0)
        }
        Some(Command::Config { command }) => config_command(command),
        Some(Command::Doctor) => doctor(&runtime).await,
        Some(Command::Completions { shell }) => {
            generate(shell, &mut Cli::command(), "portui", &mut io::stdout());
            Ok(0)
        }
    }
}

async fn list(runtime: &AppRuntime, args: ListArgs) -> Result<i32> {
    let mut snapshot = runtime
        .snapshot(args.all_containers)
        .await
        .map_err(anyhow::Error::msg)?;
    snapshot.bindings.retain(|binding| {
        args.source.is_none_or(|source| match source {
            SourceFilter::Host => binding.source == PortSource::Host,
            SourceFilter::Docker => binding.source == PortSource::Docker,
        }) && args.project.as_ref().is_none_or(|project| {
            binding.project.as_ref().map(|value| &value.name) == Some(project)
        })
    });
    if args.json || matches!(args.format, OutputFormat::Json) {
        print_json(&snapshot)?;
    } else {
        print_table(&snapshot.bindings);
        print_warnings(&snapshot);
    }
    Ok(0)
}

async fn inspect(runtime: &AppRuntime, args: InspectArgs) -> Result<i32> {
    if let Some(container) = args.container {
        let container = runtime
            .inspect_container(&container)
            .await
            .map_err(anyhow::Error::msg)?;
        if matches!(args.format, OutputFormat::Json) {
            println!(
                "{}",
                serde_json::to_string_pretty(&JsonDocument::new(
                    json!({ "container": container })
                ))?
            );
        } else {
            println!("{container:#?}");
        }
        return Ok(0);
    }
    let snapshot = runtime.snapshot(false).await.map_err(anyhow::Error::msg)?;
    let matches = snapshot
        .bindings
        .iter()
        .filter(|binding| {
            args.port.is_some_and(|port| binding.local_port == port)
                || args.pid.is_some_and(|pid| binding.owner_pid == Some(pid))
        })
        .cloned()
        .collect::<Vec<_>>();
    if matches.is_empty() {
        bail!("no matching listener found");
    }
    if matches!(args.format, OutputFormat::Json) {
        println!(
            "{}",
            serde_json::to_string_pretty(&JsonDocument::new(json!({ "ports": matches })))?
        );
    } else {
        print_table(&matches);
        for binding in matches {
            if let Some(process) = &binding.process {
                println!("Command: {}", process.display_command());
                if let Some(directory) = &process.current_directory {
                    println!("Directory: {}", directory.display());
                }
            }
            let suggestion = suggest_address(&binding);
            println!(
                "{}: {}",
                if suggestion.url.is_some() {
                    "Suggested URL"
                } else {
                    "Address"
                },
                suggestion
                    .url
                    .map_or(suggestion.address, |url| url.to_string())
            );
        }
    }
    Ok(0)
}

async fn check(runtime: &AppRuntime, args: CheckArgs) -> Result<i32> {
    let (address, port) = match parse_binding(&args.binding) {
        Ok(binding) => binding,
        Err(error) => {
            eprintln!("portui: {error:#}");
            return Ok(2);
        }
    };
    let protocol = protocol(args.protocol);
    let snapshot = runtime.snapshot(false).await.map_err(anyhow::Error::msg)?;
    let result = evaluate(&snapshot.bindings, address, port, protocol)?;
    if args.json || matches!(args.format, OutputFormat::Json) {
        println!(
            "{}",
            serde_json::to_string_pretty(&JsonDocument::new(json!({ "check": result })))?
        );
    } else {
        match result.verdict {
            ConflictVerdict::Available => println!("Port {port}/{protocol} is available."),
            ConflictVerdict::Occupied => {
                println!("Port {port}/{protocol} is already in use.");
                print_table(&result.matches);
            }
            ConflictVerdict::Indeterminate => {
                println!(
                    "Port {port}/{protocol} availability is indeterminate: {}",
                    result
                        .reason
                        .as_deref()
                        .unwrap_or("insufficient capability")
                );
                print_table(&result.matches);
            }
        }
    }
    Ok(match result.verdict {
        ConflictVerdict::Available => 0,
        ConflictVerdict::Occupied => 1,
        ConflictVerdict::Indeterminate => 3,
    })
}

async fn run_preflight(runtime: &AppRuntime, args: RunArgs) -> Result<i32> {
    let snapshot = runtime.snapshot(false).await.map_err(anyhow::Error::msg)?;
    let mut targets = args
        .port
        .into_iter()
        .map(|port| (None, port))
        .collect::<Vec<_>>();
    for binding in args.bind {
        match parse_binding(&binding) {
            Ok(binding) => targets.push(binding),
            Err(error) => {
                eprintln!("portui: {error:#}");
                return Ok(2);
            }
        }
    }
    for (address, port) in targets {
        let result = evaluate(&snapshot.bindings, address, port, TransportProtocol::Tcp)?;
        if result.verdict != ConflictVerdict::Available {
            eprintln!("Refusing to run: port {port}/tcp is {:?}.", result.verdict);
            print_table(&result.matches);
            return Ok(if result.verdict == ConflictVerdict::Occupied {
                1
            } else {
                3
            });
        }
    }
    let (program, command_args) = args.command.split_first().context("missing command")?;
    let status = ProcessCommand::new(program).args(command_args).status()?;
    Ok(status.code().unwrap_or(1))
}

async fn process_action(runtime: &AppRuntime, args: ProcessActionArgs, force: bool) -> Result<i32> {
    let process = runtime
        .process_identity(args.pid)
        .map_err(anyhow::Error::msg)?;
    println!(
        "{} PID {} ({})\nCommand: {}",
        if force { "Force kill" } else { "Terminate" },
        process.pid,
        process.name,
        process.display_command()
    );
    confirm(args.yes)?;
    println!(
        "{}",
        runtime
            .terminate_process(&process.fingerprint(), force, args.allow_protected)
            .await
            .map_err(anyhow::Error::msg)?
    );
    Ok(0)
}

async fn kill(runtime: &AppRuntime, args: KillArgs) -> Result<i32> {
    if !args.force {
        bail!("force kill requires --force");
    }
    process_action(runtime, args.action, true).await
}

async fn docker(runtime: &AppRuntime, command: DockerCommand) -> Result<i32> {
    match command {
        DockerCommand::Stop(args) => {
            let container = runtime
                .inspect_container(&args.container)
                .await
                .map_err(anyhow::Error::msg)?;
            println!(
                "Stop Docker container {} ({})",
                container.name, container.short_id
            );
            confirm(args.yes)?;
            println!(
                "{}",
                runtime
                    .stop_docker(&container)
                    .await
                    .map_err(anyhow::Error::msg)?
            );
            Ok(0)
        }
    }
}

fn config_command(command: ConfigCommand) -> Result<i32> {
    match command {
        ConfigCommand::Path => {
            println!(
                "{}",
                config_path()
                    .context("configuration directory unavailable")?
                    .display()
            );
        }
        ConfigCommand::Show => println!("{}", toml::to_string_pretty(&portui_config::load()?)?),
        ConfigCommand::Validate => {
            validate(&portui_config::load()?)?;
            println!("Configuration is valid.");
        }
    }
    Ok(0)
}

async fn doctor(runtime: &AppRuntime) -> Result<i32> {
    let snapshot = runtime.snapshot(false).await.map_err(anyhow::Error::msg)?;
    println!("Network capabilities: {:#?}", snapshot.capabilities);
    println!("Listening sockets: {}", snapshot.bindings.len());
    print_warnings(&snapshot);
    Ok(0)
}

fn confirm(yes: bool) -> Result<()> {
    if yes {
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        bail!("noninteractive destructive actions require --yes");
    }
    print!("Proceed? [y/N] ");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    if input.trim().eq_ignore_ascii_case("y") {
        Ok(())
    } else {
        bail!("cancelled")
    }
}

fn parse_binding(value: &str) -> Result<(Option<IpAddr>, u16)> {
    if let Ok(port) = value.parse::<u16>() {
        if port == 0 {
            bail!("port must be greater than zero");
        }
        return Ok((None, port));
    }
    let socket = value
        .parse::<SocketAddr>()
        .with_context(|| format!("invalid port or binding: {value}"))?;
    if socket.port() == 0 {
        bail!("port must be greater than zero");
    }
    Ok((Some(socket.ip()), socket.port()))
}

fn protocol(value: ProtocolArg) -> TransportProtocol {
    match value {
        ProtocolArg::Tcp => TransportProtocol::Tcp,
        ProtocolArg::Udp => TransportProtocol::Udp,
    }
}

fn print_json(snapshot: &NetworkSnapshot) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(&JsonDocument::new(json!({
            "capabilities": snapshot.capabilities,
            "warnings": snapshot.warnings,
            "ports": snapshot.bindings,
        })))?
    );
    Ok(())
}

fn print_table(bindings: &[PortBinding]) {
    println!(
        "PORT   PROTO  ADDRESS                 PROCESS              PID      SOURCE   PROJECT"
    );
    for binding in bindings {
        println!(
            "{:<6} {:<6} {:<23} {:<20} {:<8} {:<8} {}",
            binding.local_port,
            binding.protocol.to_string().to_ascii_uppercase(),
            binding.local_address,
            process_name(binding),
            binding
                .owner_pid
                .map_or_else(|| "-".into(), |pid| pid.to_string()),
            source_name(binding),
            binding
                .project
                .as_ref()
                .map_or("-", |project| project.name.as_str()),
        );
    }
}

fn print_warnings(snapshot: &NetworkSnapshot) {
    for warning in &snapshot.warnings {
        eprintln!("warning: {warning:?}");
    }
}

fn process_name(binding: &PortBinding) -> &str {
    binding
        .container
        .as_ref()
        .and_then(|container| container.compose_service.as_deref())
        .or_else(|| {
            binding
                .container
                .as_ref()
                .map(|container| container.name.as_str())
        })
        .or_else(|| {
            binding
                .process
                .as_ref()
                .map(|process| process.name.as_str())
        })
        .unwrap_or("<restricted>")
}

fn source_name(binding: &PortBinding) -> &'static str {
    match binding.source {
        PortSource::Host => "host",
        PortSource::Docker | PortSource::DockerProxy => "docker",
        PortSource::Unknown => "unknown",
    }
}
