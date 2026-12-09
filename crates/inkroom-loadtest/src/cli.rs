//! Command-line argument parsing for `inkroom-loadtest`.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};

/// Output format for the loadtest summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    /// Human-readable summary table to stdout.
    Text,
    /// Machine-readable JSON report to stdout.
    Json,
    /// CSV time-series + summary to stdout.
    Csv,
}

/// Parsed CLI configuration for `inkroom-loadtest`.
#[derive(Debug, Clone)]
pub struct LoadtestConfig {
    /// Number of concurrent rooms (`boards`).
    pub rooms: usize,
    /// Number of simulated WebSocket clients per room.
    pub clients_per_room: usize,
    /// Total load generation duration.
    pub duration: Duration,
    /// Draw (Yjs `UPDATE`) rate per client in operations/second.
    pub draw_rate_per_sec: f64,
    /// Cursor (`PRESENCE_LOCAL`) rate per client in operations/second.
    pub cursor_rate_per_sec: f64,
    /// Interval between RSS and Prometheus `/metrics` samples.
    pub rss_interval: Duration,
    /// Base HTTP URL of the target `inkroom-server` (e.g. `http://127.0.0.1:8080`).
    pub http_url: Option<String>,
    /// Base WebSocket URL of the target `inkroom-server` (derived from `http_url` if omitted).
    pub ws_url: Option<String>,
    /// Prometheus `/metrics` URL of the target `inkroom-server`.
    pub metrics_url: Option<String>,
    /// Spawn a local `inkroom-server` + local JWKS server for self-contained runs.
    pub spawn_local: bool,
    /// Path to `inkroom-server` binary when `--spawn-local` is set.
    pub server_bin: Option<PathBuf>,
    /// Postgres connection URL (used with `--spawn-local` or to upgrade loadtest owners to Pro).
    pub database_url: Option<String>,
    /// Optional server PID for direct `/proc/<pid>/status` RSS sampling.
    pub server_pid: Option<u32>,
    /// Target document payload size (bytes) for the reconnect resync benchmark (`0` disables).
    pub resync_bytes: usize,
    /// Output format on stdout.
    pub format: OutputFormat,
    /// Optional path to write JSON report.
    pub json_out: Option<PathBuf>,
    /// Optional path to write CSV RSS/metrics time-series.
    pub csv_out: Option<PathBuf>,
    /// Optional max broadcast p99 latency threshold in milliseconds.
    pub max_broadcast_p99_ms: Option<f64>,
    /// Optional max cursor p95 latency threshold in milliseconds.
    pub max_cursor_p95_ms: Option<f64>,
    /// Optional max resync p95 latency threshold in milliseconds.
    pub max_resync_p95_ms: Option<f64>,
    /// Optional max peak RSS threshold in MiB.
    pub max_rss_mib: Option<f64>,
    /// Optional max RSS growth percentage threshold (last vs first steady-state sample).
    pub max_rss_growth_pct: Option<f64>,
}

impl Default for LoadtestConfig {
    fn default() -> Self {
        Self {
            rooms: 10,
            clients_per_room: 5,
            duration: Duration::from_secs(30),
            draw_rate_per_sec: 5.0,
            cursor_rate_per_sec: 20.0,
            rss_interval: Duration::from_secs(10),
            http_url: None,
            ws_url: None,
            metrics_url: None,
            spawn_local: false,
            server_bin: None,
            database_url: std::env::var("DATABASE_URL").ok(),
            server_pid: None,
            resync_bytes: 1024 * 1024,
            format: OutputFormat::Text,
            json_out: None,
            csv_out: None,
            max_broadcast_p99_ms: None,
            max_cursor_p95_ms: None,
            max_resync_p95_ms: None,
            max_rss_mib: None,
            max_rss_growth_pct: None,
        }
    }
}

/// Result of CLI parsing.
pub enum ParseOutcome {
    /// Proceed with the given configuration.
    Run(Box<LoadtestConfig>),
    /// `--help` was requested; print help and exit 0.
    Help,
}

/// Print CLI usage text.
pub fn print_help() {
    println!(
        "\
inkroom-loadtest — WebSocket load and soak test generator for Inkroom

USAGE:
  inkroom-loadtest [OPTIONS]

OPTIONS:
  --rooms <N>                  Number of rooms (default: 10)
  --clients-per-room <M>       Simulated yrs clients per room (default: 5)
  --duration <DUR>             Test duration, e.g. 30s, 5m, 1h, 3600s (default: 30s)
  --draw-rate <RATE>           Draws per client per second, e.g. 5/s or 5 (default: 5/s)
  --cursor-rate <RATE>         Cursors per client per second, e.g. 20/s or 20 (default: 20/s)
  --rss-interval <DUR>         RSS/metrics sample interval (default: 10s)
  --http-url <URL>             Target server HTTP URL (e.g. http://127.0.0.1:8080)
  --ws-url <URL>               Target server WS URL (derived from --http-url if omitted)
  --metrics-url <URL>          Target server Prometheus /metrics URL
  --spawn-local                Spawn a local inkroom-server + JWKS server
  --server-bin <PATH>          Path to inkroom-server binary (with --spawn-local)
  --database-url <URL>         Postgres URL (defaults to DATABASE_URL env var)
  --server-pid <PID>           Server PID for /proc/<pid>/status VmRSS sampling
  --resync-bytes <BYTES>       Target doc size for reconnect resync test, 0 to skip (default: 1048576)
  --format <text|json|csv>     Stdout output format (default: text)
  --json-out <PATH>            Write full JSON report to file
  --csv-out <PATH>             Write RSS/metrics time-series CSV to file
  --max-broadcast-p99-ms <MS>  Fail if client broadcast p99 exceeds MS
  --max-cursor-p95-ms <MS>     Fail if cursor p95 exceeds MS
  --max-resync-p95-ms <MS>     Fail if 1 MiB resync p95 exceeds MS
  --max-rss-mib <MIB>          Fail if peak server RSS exceeds MIB
  --max-rss-growth-pct <PCT>   Fail if RSS growth exceeds PCT
  -h, --help                   Show this help message"
    );
}

/// Parse CLI arguments from an iterator of strings (excluding argv[0]).
pub fn parse_args<I>(args: I) -> anyhow::Result<ParseOutcome>
where
    I: IntoIterator<Item = String>,
{
    let mut cfg = LoadtestConfig::default();
    let mut iter = args.into_iter();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(ParseOutcome::Help),
            "--spawn-local" => cfg.spawn_local = true,
            "--rooms" => {
                let v = next_val(&mut iter, "--rooms")?;
                cfg.rooms = v.parse::<usize>().context("--rooms must be an integer")?;
                if cfg.rooms == 0 {
                    bail!("--rooms must be >= 1");
                }
            }
            "--clients-per-room" => {
                let v = next_val(&mut iter, "--clients-per-room")?;
                cfg.clients_per_room = v
                    .parse::<usize>()
                    .context("--clients-per-room must be an integer")?;
                if cfg.clients_per_room == 0 {
                    bail!("--clients-per-room must be >= 1");
                }
            }
            "--duration" => {
                let v = next_val(&mut iter, "--duration")?;
                cfg.duration = parse_duration(&v).context("--duration")?;
            }
            "--draw-rate" => {
                let v = next_val(&mut iter, "--draw-rate")?;
                cfg.draw_rate_per_sec = parse_rate(&v).context("--draw-rate")?;
            }
            "--cursor-rate" => {
                let v = next_val(&mut iter, "--cursor-rate")?;
                cfg.cursor_rate_per_sec = parse_rate(&v).context("--cursor-rate")?;
            }
            "--rss-interval" => {
                let v = next_val(&mut iter, "--rss-interval")?;
                cfg.rss_interval = parse_duration(&v).context("--rss-interval")?;
                if cfg.rss_interval.is_zero() {
                    bail!("--rss-interval must be > 0");
                }
            }
            "--http-url" => cfg.http_url = Some(next_val(&mut iter, "--http-url")?),
            "--ws-url" => cfg.ws_url = Some(next_val(&mut iter, "--ws-url")?),
            "--metrics-url" => cfg.metrics_url = Some(next_val(&mut iter, "--metrics-url")?),
            "--server-bin" => {
                cfg.server_bin = Some(PathBuf::from(next_val(&mut iter, "--server-bin")?));
            }
            "--database-url" => cfg.database_url = Some(next_val(&mut iter, "--database-url")?),
            "--server-pid" => {
                let v = next_val(&mut iter, "--server-pid")?;
                cfg.server_pid = Some(v.parse::<u32>().context("--server-pid must be a PID")?);
            }
            "--resync-bytes" => {
                let v = next_val(&mut iter, "--resync-bytes")?;
                cfg.resync_bytes = v
                    .parse::<usize>()
                    .context("--resync-bytes must be an integer")?;
            }
            "--format" => {
                let v = next_val(&mut iter, "--format")?;
                cfg.format = match v.as_str() {
                    "text" => OutputFormat::Text,
                    "json" => OutputFormat::Json,
                    "csv" => OutputFormat::Csv,
                    other => bail!("unknown --format '{other}'; expected text, json, or csv"),
                };
            }
            "--json-out" => cfg.json_out = Some(PathBuf::from(next_val(&mut iter, "--json-out")?)),
            "--csv-out" => cfg.csv_out = Some(PathBuf::from(next_val(&mut iter, "--csv-out")?)),
            "--max-broadcast-p99-ms" => {
                let v = next_val(&mut iter, "--max-broadcast-p99-ms")?;
                cfg.max_broadcast_p99_ms = Some(parse_positive_f64(&v, "--max-broadcast-p99-ms")?);
            }
            "--max-cursor-p95-ms" => {
                let v = next_val(&mut iter, "--max-cursor-p95-ms")?;
                cfg.max_cursor_p95_ms = Some(parse_positive_f64(&v, "--max-cursor-p95-ms")?);
            }
            "--max-resync-p95-ms" => {
                let v = next_val(&mut iter, "--max-resync-p95-ms")?;
                cfg.max_resync_p95_ms = Some(parse_positive_f64(&v, "--max-resync-p95-ms")?);
            }
            "--max-rss-mib" => {
                let v = next_val(&mut iter, "--max-rss-mib")?;
                cfg.max_rss_mib = Some(parse_positive_f64(&v, "--max-rss-mib")?);
            }
            "--max-rss-growth-pct" => {
                let v = next_val(&mut iter, "--max-rss-growth-pct")?;
                cfg.max_rss_growth_pct = Some(parse_positive_f64(&v, "--max-rss-growth-pct")?);
            }
            other => bail!("unknown option '{other}' (pass --help for usage)"),
        }
    }

    if !cfg.spawn_local && cfg.http_url.is_none() {
        cfg.spawn_local = true;
    }

    Ok(ParseOutcome::Run(Box::new(cfg)))
}

fn next_val(iter: &mut impl Iterator<Item = String>, flag: &str) -> anyhow::Result<String> {
    iter.next()
        .with_context(|| format!("{flag} requires a value"))
}

fn parse_positive_f64(raw: &str, flag: &str) -> anyhow::Result<f64> {
    let v = raw
        .parse::<f64>()
        .with_context(|| format!("{flag} must be a number"))?;
    if !v.is_finite() || v <= 0.0 {
        bail!("{flag} must be finite and > 0");
    }
    Ok(v)
}

/// Parse a duration string like `3600s`, `60m`, `1h`, `500ms`, or bare integer seconds.
pub fn parse_duration(raw: &str) -> anyhow::Result<Duration> {
    let s = raw.trim();
    if let Some(num) = s.strip_suffix("ms") {
        let ms: u64 = num.trim().parse().context("invalid millisecond duration")?;
        return Ok(Duration::from_millis(ms));
    }
    if let Some(num) = s.strip_suffix('s') {
        let secs: u64 = num.trim().parse().context("invalid seconds duration")?;
        return Ok(Duration::from_secs(secs));
    }
    if let Some(num) = s.strip_suffix('m') {
        let mins: u64 = num.trim().parse().context("invalid minutes duration")?;
        return Ok(Duration::from_secs(mins.saturating_mul(60)));
    }
    if let Some(num) = s.strip_suffix('h') {
        let hrs: u64 = num.trim().parse().context("invalid hours duration")?;
        return Ok(Duration::from_secs(hrs.saturating_mul(3600)));
    }
    let secs: u64 = s
        .parse()
        .context("invalid duration; use e.g. 30s, 5m, 1h")?;
    Ok(Duration::from_secs(secs))
}

/// Parse a rate string like `5/s`, `20/s`, or `5.0`.
pub fn parse_rate(raw: &str) -> anyhow::Result<f64> {
    let s = raw.trim();
    let num = s.strip_suffix("/s").unwrap_or(s).trim();
    let v: f64 = num.parse().context("invalid rate; use e.g. 5/s or 5")?;
    if !v.is_finite() || v < 0.0 {
        bail!("rate must be finite and >= 0");
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_testing_md_command() {
        let args = [
            "--rooms",
            "50",
            "--clients-per-room",
            "10",
            "--duration",
            "3600s",
            "--draw-rate",
            "5/s",
            "--cursor-rate",
            "20/s",
        ]
        .into_iter()
        .map(str::to_owned);

        let ParseOutcome::Run(cfg) = parse_args(args).expect("parse succeeds") else {
            panic!("expected Run");
        };
        assert_eq!(cfg.rooms, 50);
        assert_eq!(cfg.clients_per_room, 10);
        assert_eq!(cfg.duration, Duration::from_secs(3600));
        assert!((cfg.draw_rate_per_sec - 5.0).abs() < f64::EPSILON);
        assert!((cfg.cursor_rate_per_sec - 20.0).abs() < f64::EPSILON);
    }

    #[test]
    fn parses_durations_and_rates() {
        assert_eq!(
            parse_duration("500ms").expect("ms"),
            Duration::from_millis(500)
        );
        assert_eq!(parse_duration("45s").expect("s"), Duration::from_secs(45));
        assert_eq!(parse_duration("5m").expect("m"), Duration::from_secs(300));
        assert_eq!(parse_duration("1h").expect("h"), Duration::from_secs(3600));
        assert!((parse_rate("12.5/s").expect("rate") - 12.5).abs() < f64::EPSILON);
    }
}
