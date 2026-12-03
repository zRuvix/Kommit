mod chat;
mod cli;
mod config;
mod git;
mod model;
mod tools;

fn main() -> std::process::ExitCode {
    cli::run()
}
