mod args;
mod commands;
mod runtime;
mod terminal;

use clap::Parser;

#[tokio::main]
async fn main() {
    terminal::init_logging();
    let code = match commands::execute(args::Cli::parse()).await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("portui: {error:#}");
            4
        }
    };
    std::process::exit(code);
}
