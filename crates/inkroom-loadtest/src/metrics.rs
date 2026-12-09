//! HDR histograms, RSS sampling, Prometheus `/metrics` scraping, and CSV/JSON reporting.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::Context;
use hdrhistogram::Histogram;
use serde::Serialize;

use crate::cli::LoadtestConfig;

/// Upper bound for HDR histograms in microseconds (60 seconds).
const MAX_LATENCY_US: u64 = 60_000_000;

/// Summary percentiles for one latency distribution in milliseconds.
#[derive(Debug, Clone, Serialize)]
pub struct LatencySummary {
    /// Total recorded samples.
    pub count: u64,
    /// Minimum observed latency (ms).
    pub min_ms: f64,
    /// 50th percentile latency (ms).
    pub p50_ms: f64,
    /// 95th percentile latency (ms).
    pub p95_ms: f64,
    /// 99th percentile latency (ms).
    pub p99_ms: f64,
    /// Maximum observed latency (ms).
    pub max_ms: f64,
}

impl LatencySummary {
    /// Summarize an [`hdrhistogram::Histogram`] storing microseconds.
    pub fn from_hist(hist: &Histogram<u64>) -> Self {
        if hist.is_empty() {
            return Self {
                count: 0,
                min_ms: 0.0,
                p50_ms: 0.0,
                p95_ms: 0.0,
                p99_ms: 0.0,
                max_ms: 0.0,
            };
        }
        Self {
            count: hist.len(),
            min_ms: hist.min() as f64 / 1000.0,
            p50_ms: hist.value_at_quantile(0.50) as f64 / 1000.0,
            p95_ms: hist.value_at_quantile(0.95) as f64 / 1000.0,
            p99_ms: hist.value_at_quantile(0.99) as f64 / 1000.0,
            max_ms: hist.max() as f64 / 1000.0,
        }
    }
}

/// Thread-safe / mergeable collection of HDR histograms.
pub struct LatencyHistograms {
    /// Client A `UPDATE` send -> Client B `UPDATE` receive+apply (us).
    pub broadcast: Histogram<u64>,
    /// Client A `PRESENCE_LOCAL` send -> Client B `PRESENCE_BATCH` receive (us).
    pub cursor: Histogram<u64>,
    /// Reconnect WS connect + `SYNC_STEP1` -> `SYNC_STEP2` receive+apply (us).
    pub resync: Histogram<u64>,
}

impl LatencyHistograms {
    /// Construct empty HDR histograms with 3 significant digits.
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            broadcast: Histogram::new_with_bounds(1, MAX_LATENCY_US, 3)
                .context("create broadcast histogram")?,
            cursor: Histogram::new_with_bounds(1, MAX_LATENCY_US, 3)
                .context("create cursor histogram")?,
            resync: Histogram::new_with_bounds(1, MAX_LATENCY_US, 3)
                .context("create resync histogram")?,
        })
    }

    /// Record a broadcast latency sample in microseconds (clamped to histogram bounds).
    pub fn record_broadcast_us(&mut self, us: u64) {
        let clamped = us.clamp(1, MAX_LATENCY_US);
        let _ = self.broadcast.record(clamped);
    }

    /// Record a cursor latency sample in microseconds (clamped to histogram bounds).
    pub fn record_cursor_us(&mut self, us: u64) {
        let clamped = us.clamp(1, MAX_LATENCY_US);
        let _ = self.cursor.record(clamped);
    }

    /// Record a resync latency sample in microseconds (clamped to histogram bounds).
    pub fn record_resync_us(&mut self, us: u64) {
        let clamped = us.clamp(1, MAX_LATENCY_US);
        let _ = self.resync.record(clamped);
    }

    /// Merge another [`LatencyHistograms`] into `self`.
    pub fn merge_from(&mut self, other: &Self) {
        let _ = self.broadcast.add(&other.broadcast);
        let _ = self.cursor.add(&other.cursor);
        let _ = self.resync.add(&other.resync);
    }
}

/// One periodic sample of server RSS and Prometheus gauges/counters.
#[derive(Debug, Clone, Serialize)]
pub struct RssSample {
    /// Seconds elapsed since load generation started.
    pub elapsed_secs: f64,
    /// Server resident set size in bytes.
    pub rss_bytes: u64,
    /// Active rooms gauge (`rooms_active`).
    pub rooms_active: Option<u64>,
    /// Active WebSocket connections gauge (`connections_active`).
    pub connections_active: Option<u64>,
    /// Total inbound WS frames (`ws_frames_in_total`).
    pub ws_frames_in_total: Option<u64>,
    /// Total outbound WS frames (`ws_frames_out_total`).
    pub ws_frames_out_total: Option<u64>,
    /// Total dropped lossy frames (`ws_dropped_lossy_total`).
    pub ws_dropped_lossy_total: Option<u64>,
    /// Total backpressure disconnects (`ws_backpressure_disconnects_total`).
    pub ws_backpressure_disconnects_total: Option<u64>,
}

/// Server-side `room_update_apply_seconds` summary estimated from Prometheus buckets.
#[derive(Debug, Clone, Serialize)]
pub struct ServerApplySummary {
    /// Total update apply count.
    pub count: u64,
    /// Mean apply duration (ms).
    pub mean_ms: f64,
    /// Bucket upper-bound estimate for p50 (ms).
    pub p50_le_ms: f64,
    /// Bucket upper-bound estimate for p95 (ms).
    pub p95_le_ms: f64,
    /// Bucket upper-bound estimate for p99 (ms).
    pub p99_le_ms: f64,
}

/// Parsed subset of Prometheus `/metrics` exposition text.
#[derive(Debug, Clone, Default)]
pub struct ScrapedMetrics {
    /// `process_resident_bytes` gauge.
    pub rss_bytes: Option<u64>,
    /// `rooms_active` gauge.
    pub rooms_active: Option<u64>,
    /// `connections_active` gauge.
    pub connections_active: Option<u64>,
    /// Sum of `ws_frames_in_total` across all `type` labels.
    pub ws_frames_in_total: u64,
    /// Sum of `ws_frames_out_total` across all `type` labels.
    pub ws_frames_out_total: u64,
    /// `ws_dropped_lossy_total` counter.
    pub ws_dropped_lossy_total: Option<u64>,
    /// `ws_backpressure_disconnects_total` counter.
    pub ws_backpressure_disconnects_total: Option<u64>,
    /// `(le_seconds, cumulative_count)` buckets for `room_update_apply_seconds`.
    pub apply_buckets: Vec<(f64, u64)>,
    /// `room_update_apply_seconds_sum`.
    pub apply_sum_secs: Option<f64>,
    /// `room_update_apply_seconds_count`.
    pub apply_count: Option<u64>,
}

impl ScrapedMetrics {
    /// Parse Prometheus text exposition format.
    pub fn parse(body: &str) -> Self {
        let mut out = Self::default();
        for line in body.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let Some((name_and_labels, val_str)) = split_metric_line(trimmed) else {
                continue;
            };
            let Ok(parsed_f64) = val_str.parse::<f64>() else {
                continue;
            };
            let parsed_u64 = if parsed_f64.is_finite() && parsed_f64 >= 0.0 {
                parsed_f64.round() as u64
            } else {
                0
            };

            let metric_name = name_and_labels.split('{').next().unwrap_or(name_and_labels);

            match metric_name {
                "process_resident_bytes" => out.rss_bytes = Some(parsed_u64),
                "rooms_active" => out.rooms_active = Some(parsed_u64),
                "connections_active" => out.connections_active = Some(parsed_u64),
                "ws_frames_in_total" => out.ws_frames_in_total += parsed_u64,
                "ws_frames_out_total" => out.ws_frames_out_total += parsed_u64,
                "ws_dropped_lossy_total" => out.ws_dropped_lossy_total = Some(parsed_u64),
                "ws_backpressure_disconnects_total" => {
                    out.ws_backpressure_disconnects_total = Some(parsed_u64);
                }
                "room_update_apply_seconds_sum" => out.apply_sum_secs = Some(parsed_f64),
                "room_update_apply_seconds_count" => out.apply_count = Some(parsed_u64),
                "room_update_apply_seconds_bucket" => {
                    if let Some(le) = extract_label(name_and_labels, "le") {
                        let bound = if le == "+Inf" {
                            f64::INFINITY
                        } else {
                            le.parse::<f64>().unwrap_or(f64::INFINITY)
                        };
                        out.apply_buckets.push((bound, parsed_u64));
                    }
                }
                _ => {}
            }
        }
        out.apply_buckets.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// Compute [`ServerApplySummary`] from scraped `room_update_apply_seconds` buckets.
    pub fn server_apply_summary(&self) -> Option<ServerApplySummary> {
        let count = self.apply_count?;
        if count == 0 || self.apply_buckets.is_empty() {
            return None;
        }
        let mean_ms = self
            .apply_sum_secs
            .map_or(0.0, |s| (s / count as f64) * 1000.0);
        let p50_le_ms = bucket_quantile_ms(&self.apply_buckets, count, 0.50);
        let p95_le_ms = bucket_quantile_ms(&self.apply_buckets, count, 0.95);
        let p99_le_ms = bucket_quantile_ms(&self.apply_buckets, count, 0.99);
        Some(ServerApplySummary {
            count,
            mean_ms,
            p50_le_ms,
            p95_le_ms,
            p99_le_ms,
        })
    }
}

fn split_metric_line(line: &str) -> Option<(&str, &str)> {
    // Handles optional trailing timestamp after value.
    let mut parts = line.split_whitespace();
    let name_labels = parts.next()?;
    let val = parts.next()?;
    Some((name_labels, val))
}

fn extract_label<'a>(name_and_labels: &'a str, key: &str) -> Option<&'a str> {
    let start = name_and_labels.find('{')?;
    let labels = &name_and_labels[start + 1..name_and_labels.len().saturating_sub(1)];
    for pair in labels.split(',') {
        let pair = pair.trim();
        if let Some((k, v)) = pair.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().trim_matches('"'));
        }
    }
    None
}

fn bucket_quantile_ms(buckets: &[(f64, u64)], total: u64, q: f64) -> f64 {
    let target = ((total as f64) * q).ceil() as u64;
    for &(le_secs, cum_count) in buckets {
        if cum_count >= target {
            return if le_secs.is_finite() {
                le_secs * 1000.0
            } else {
                f64::INFINITY
            };
        }
    }
    0.0
}

/// Read `VmRSS` in bytes from `/proc/<pid>/status` on Linux.
pub fn read_proc_rss_bytes(pid: u32) -> Option<u64> {
    let path = format!("/proc/{pid}/status");
    let contents = std::fs::read_to_string(path).ok()?;
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb_str = rest.split_whitespace().next()?;
            let kb = kb_str.parse::<u64>().ok()?;
            return Some(kb.saturating_mul(1024));
        }
    }
    None
}

/// Full structured report produced by a loadtest run.
#[derive(Debug, Clone, Serialize)]
pub struct LoadtestReport {
    /// Number of rooms simulated.
    pub rooms: usize,
    /// Number of clients per room.
    pub clients_per_room: usize,
    /// Total simulated connections (`rooms * clients_per_room`).
    pub total_connections: usize,
    /// Actual load generation duration in seconds.
    pub duration_secs: f64,
    /// Configured draw rate per client (ops/s).
    pub draw_rate_per_sec: f64,
    /// Configured cursor rate per client (ops/s).
    pub cursor_rate_per_sec: f64,
    /// Total draw `UPDATE` frames sent by clients.
    pub draws_sent: u64,
    /// Total cursor `PRESENCE_LOCAL` frames sent by clients.
    pub cursors_sent: u64,
    /// Total client errors / unexpected disconnects.
    pub client_errors: u64,
    /// Client-observed broadcast latency HDR summary.
    pub broadcast_latency: LatencySummary,
    /// Client-observed cursor latency HDR summary.
    pub cursor_latency: LatencySummary,
    /// Reconnect resync latency HDR summary (1 MiB doc).
    pub resync_latency: LatencySummary,
    /// Server-side `room_update_apply_seconds` summary from `/metrics`.
    pub server_apply: Option<ServerApplySummary>,
    /// Initial RSS in MiB (first sample after ramp-up).
    pub initial_rss_mib: f64,
    /// Peak RSS in MiB across all samples.
    pub peak_rss_mib: f64,
    /// Final RSS in MiB (last sample during steady load).
    pub final_rss_mib: f64,
    /// RSS growth percentage from initial steady sample to final sample.
    pub rss_growth_pct: f64,
    /// Memory per connection estimate (KiB) based on peak RSS delta or peak/connections.
    pub rss_per_conn_kib: f64,
    /// Active rooms after all clients disconnect (post-idle check).
    pub post_disconnect_rooms_active: Option<u64>,
    /// Active connections after all clients disconnect.
    pub post_disconnect_connections_active: Option<u64>,
    /// Periodic RSS and server metric samples.
    pub samples: Vec<RssSample>,
}

impl LoadtestReport {
    /// Render a concise human-readable summary.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "=== Inkroom Loadtest Report ({} rooms x {} clients = {} conns, {:.1}s) ===",
            self.rooms, self.clients_per_room, self.total_connections, self.duration_secs
        );
        let _ = writeln!(
            out,
            "Throughput: draws_sent={} cursors_sent={} client_errors={}",
            self.draws_sent, self.cursors_sent, self.client_errors
        );
        let _ = writeln!(
            out,
            "Broadcast E2E (ms): count={} p50={:.3} p95={:.3} p99={:.3} max={:.3}",
            self.broadcast_latency.count,
            self.broadcast_latency.p50_ms,
            self.broadcast_latency.p95_ms,
            self.broadcast_latency.p99_ms,
            self.broadcast_latency.max_ms
        );
        let _ = writeln!(
            out,
            "Cursor E2E (ms):    count={} p50={:.3} p95={:.3} p99={:.3} max={:.3}",
            self.cursor_latency.count,
            self.cursor_latency.p50_ms,
            self.cursor_latency.p95_ms,
            self.cursor_latency.p99_ms,
            self.cursor_latency.max_ms
        );
        let _ = writeln!(
            out,
            "Resync 1MiB (ms):   count={} p50={:.3} p95={:.3} p99={:.3} max={:.3}",
            self.resync_latency.count,
            self.resync_latency.p50_ms,
            self.resync_latency.p95_ms,
            self.resync_latency.p99_ms,
            self.resync_latency.max_ms
        );
        if let Some(sa) = &self.server_apply {
            let _ = writeln!(
                out,
                "Server apply (ms):  count={} mean={:.3} p50<={:.3} p95<={:.3} p99<={:.3}",
                sa.count, sa.mean_ms, sa.p50_le_ms, sa.p95_le_ms, sa.p99_le_ms
            );
        }
        let _ = writeln!(
            out,
            "Memory (MiB):       initial={:.2} peak={:.2} final={:.2} growth={:+.2}% (~{:.1} KiB/conn)",
            self.initial_rss_mib,
            self.peak_rss_mib,
            self.final_rss_mib,
            self.rss_growth_pct,
            self.rss_per_conn_kib
        );
        if let (Some(r), Some(c)) = (
            self.post_disconnect_rooms_active,
            self.post_disconnect_connections_active,
        ) {
            let _ = writeln!(
                out,
                "Post-disconnect:    rooms_active={r} connections_active={c}"
            );
        }
        out
    }

    /// Render the periodic RSS/metrics time-series as CSV.
    pub fn to_csv(&self) -> String {
        let mut out = String::from(
            "elapsed_secs,rss_bytes,rss_mib,rooms_active,connections_active,ws_frames_in_total,ws_frames_out_total,ws_dropped_lossy_total,ws_backpressure_disconnects_total\n",
        );
        for s in &self.samples {
            let _ = writeln!(
                out,
                "{:.2},{},{:.3},{},{},{},{},{},{}",
                s.elapsed_secs,
                s.rss_bytes,
                s.rss_bytes as f64 / (1024.0 * 1024.0),
                opt_u64(s.rooms_active),
                opt_u64(s.connections_active),
                opt_u64(s.ws_frames_in_total),
                opt_u64(s.ws_frames_out_total),
                opt_u64(s.ws_dropped_lossy_total),
                opt_u64(s.ws_backpressure_disconnects_total),
            );
        }
        out
    }

    /// Check optional CI regression thresholds, returning a list of violations.
    pub fn check_thresholds(&self, cfg: &LoadtestConfig) -> Vec<String> {
        let mut failures = Vec::new();
        if let Some(max_b) = cfg.max_broadcast_p99_ms
            && self.broadcast_latency.p99_ms > max_b
        {
            failures.push(format!(
                "broadcast p99 {:.3} ms > threshold {:.3} ms",
                self.broadcast_latency.p99_ms, max_b
            ));
        }
        if let Some(max_c) = cfg.max_cursor_p95_ms
            && self.cursor_latency.p95_ms > max_c
        {
            failures.push(format!(
                "cursor p95 {:.3} ms > threshold {:.3} ms",
                self.cursor_latency.p95_ms, max_c
            ));
        }
        if let Some(max_r) = cfg.max_resync_p95_ms
            && self.resync_latency.count > 0
            && self.resync_latency.p95_ms > max_r
        {
            failures.push(format!(
                "resync p95 {:.3} ms > threshold {:.3} ms",
                self.resync_latency.p95_ms, max_r
            ));
        }
        if let Some(max_rss) = cfg.max_rss_mib
            && self.peak_rss_mib > max_rss
        {
            failures.push(format!(
                "peak RSS {:.2} MiB > threshold {:.2} MiB",
                self.peak_rss_mib, max_rss
            ));
        }
        if let Some(max_growth) = cfg.max_rss_growth_pct
            && self.rss_growth_pct > max_growth
        {
            failures.push(format!(
                "RSS growth {:.2}% > threshold {:.2}%",
                self.rss_growth_pct, max_growth
            ));
        }
        if self.client_errors > 0 {
            failures.push(format!("client_errors={} > 0", self.client_errors));
        }
        failures
    }

    /// Write JSON and/or CSV output files if configured.
    pub fn write_files(&self, cfg: &LoadtestConfig) -> anyhow::Result<()> {
        if let Some(path) = &cfg.json_out {
            ensure_parent_dir(path)?;
            let json = serde_json::to_string_pretty(self).context("serialize report JSON")?;
            std::fs::write(path, json)
                .with_context(|| format!("write JSON report to {}", path.display()))?;
        }
        if let Some(path) = &cfg.csv_out {
            ensure_parent_dir(path)?;
            std::fs::write(path, self.to_csv())
                .with_context(|| format!("write CSV report to {}", path.display()))?;
        }
        Ok(())
    }
}

fn ensure_parent_dir(path: &Path) -> anyhow::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent dir {}", parent.display()))?;
    }
    Ok(())
}

fn opt_u64(v: Option<u64>) -> String {
    v.map_or_else(String::new, |n| n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prometheus_metrics_and_buckets() {
        let body = "\
# HELP process_resident_bytes Resident memory
process_resident_bytes 104857600
rooms_active 50
connections_active 500
ws_frames_in_total{type=\"UPDATE\"} 1000
ws_frames_in_total{type=\"PRESENCE_LOCAL\"} 4000
ws_frames_out_total{type=\"UPDATE\"} 9000
ws_dropped_lossy_total 2
ws_backpressure_disconnects_total 0
room_update_apply_seconds_bucket{le=\"0.0005\"} 800
room_update_apply_seconds_bucket{le=\"0.001\"} 960
room_update_apply_seconds_bucket{le=\"0.005\"} 1000
room_update_apply_seconds_bucket{le=\"+Inf\"} 1000
room_update_apply_seconds_sum 0.45
room_update_apply_seconds_count 1000
";
        let scraped = ScrapedMetrics::parse(body);
        assert_eq!(scraped.rss_bytes, Some(104_857_600));
        assert_eq!(scraped.rooms_active, Some(50));
        assert_eq!(scraped.connections_active, Some(500));
        assert_eq!(scraped.ws_frames_in_total, 5000);
        assert_eq!(scraped.ws_frames_out_total, 9000);
        assert_eq!(scraped.ws_dropped_lossy_total, Some(2));
        let summary = scraped.server_apply_summary().expect("apply summary");
        assert_eq!(summary.count, 1000);
        assert!((summary.p50_le_ms - 0.5).abs() < 1e-6);
        assert!((summary.p95_le_ms - 1.0).abs() < 1e-6);
        assert!((summary.p99_le_ms - 5.0).abs() < 1e-6);
    }

    #[test]
    fn hdr_histogram_summarizes_percentiles() {
        let mut h = LatencyHistograms::new().expect("hist");
        for i in 1..=100 {
            h.record_broadcast_us(i * 100);
        }
        let s = LatencySummary::from_hist(&h.broadcast);
        assert_eq!(s.count, 100);
        assert!(s.p50_ms >= 4.9 && s.p50_ms <= 5.1);
        assert!(s.p99_ms >= 9.8 && s.p99_ms <= 10.1);
    }
}
