//! WebSocket load and soak test generator for Inkroom (`P18-01`).

#![forbid(unsafe_code)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

mod auth;
mod cli;
mod metrics;
mod runner;

use std::process::ExitCode;

use cli::{OutputFormat, ParseOutcome, parse_args, print_help};
use runner::run_loadtest;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(passed) => {
            if passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(err) => {
            eprintln!("inkroom-loadtest error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<bool> {
    let cfg = match parse_args(std::env::args().skip(1))? {
        ParseOutcome::Help => {
            print_help();
            return Ok(true);
        }
        ParseOutcome::Run(cfg) => cfg,
    };

    let report = run_loadtest(&cfg).await?;
    report.write_files(&cfg)?;

    match cfg.format {
        OutputFormat::Text => print!("{}", report.to_text()),
        OutputFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        OutputFormat::Csv => print!("{}", report.to_csv()),
    }

    let failures = report.check_thresholds(&cfg);
    if !failures.is_empty() {
        for failure in &failures {
            eprintln!("THRESHOLD FAILED: {failure}");
        }
        return Ok(false);
    }

    Ok(true)
}

#[cfg(test)]
mod tests {
    #[test]
    fn loadtest_links_core() {
        assert_ne!(inkroom_core::crate_version(), "");
    }
}
