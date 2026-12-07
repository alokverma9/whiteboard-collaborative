//! HTTP/WebSocket server binary for Inkroom.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use inkroom_server::{
    config::Config,
    server::{serve_with_listeners, spawn_signal_handler},
    telemetry::{init_prometheus, init_tracing},
};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // Print to stderr so early config/bind failures are always visible
            // even before tracing is initialized.
            eprintln!("inkroom-server fatal error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    init_tracing(config.log_format)?;

    let metrics_handle = init_prometheus()?;
    let http_listener = TcpListener::bind(config.http_bind).await?;
    let metrics_listener = TcpListener::bind(config.metrics_bind).await?;
    let shutdown_token = spawn_signal_handler();

    serve_with_listeners(
        &config,
        http_listener,
        metrics_listener,
        metrics_handle,
        shutdown_token,
        None,
    )
    .await
}
