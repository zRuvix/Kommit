mod chat;
mod cli;
mod config;
mod git;
mod model;
#[cfg(test)]
mod testing;
mod tools;

fn main() -> std::process::ExitCode {
    cli::run()
}
