//! Headless CLI & sanitized diagnostics exporter binary for **G-Command**.

use std::process::ExitCode;

use clap::Parser;
use gcommand_cli::{run_cli, Cli, LiveHardwareBackend};
use gcommand_core::{ErrorPayload, MockHardwareSuite};

fn main() -> ExitCode {
    let cli = Cli::parse();

    let result = if cli.mock {
        let mock = MockHardwareSuite::new();
        run_cli(&cli, &mock, &[])
    } else {
        let live = LiveHardwareBackend::detect();
        run_cli(&cli, &live, live.init_notes())
    };

    match result {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            if cli.json {
                let payload = ErrorPayload::from(&err);
                if let Ok(json) = serde_json::to_string_pretty(&payload) {
                    eprintln!("{json}");
                } else {
                    eprintln!("Error: {err}");
                }
            } else {
                eprintln!("Error: {err}");
            }
            ExitCode::FAILURE
        }
    }
}
