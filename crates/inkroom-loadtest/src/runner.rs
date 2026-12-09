//! Loadtest runner: local server spawning, room/client provisioning, yrs WS clients,
//! RSS sampling, and 1 MiB reconnect resync measurement.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use inkroom_realtime::protocol::{DEFAULT_MAX_FRAME_BYTES, Frame, PresenceLocal};
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message as WsMsg, client::IntoClientRequest},
};
use uuid::Uuid;
use yrs::types::EntryChange;
use yrs::{
    Any, Doc, Map, MapRef, Observable, ReadTxn, StateVector, Transact, Update,
    updates::decoder::Decode, updates::encoder::Encode,
};

use crate::auth::{LocalJwksServer, TEST_AZP, TEST_ISSUER, mint_jwt};
use crate::cli::LoadtestConfig;
use crate::metrics::{
    LatencyHistograms, LatencySummary, LoadtestReport, RssSample, ScrapedMetrics,
    read_proc_rss_bytes,
};

type SentMap = Arc<Mutex<HashMap<(u16, u16), Instant>>>;

struct SpawnedServer {
    child: Child,
    _jwks: LocalJwksServer,
    http_url: String,
    ws_url: String,
    metrics_url: String,
    pid: u32,
}

impl Drop for SpawnedServer {
    fn drop(&mut self) {
        let pid = self.child.id().to_string();
        let _ = Command::new("kill")
            .args(["-TERM", &pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeResponse {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardResponse {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TicketResponse {
    ticket: String,
}

struct RoomProvision {
    board_id: String,
    client_tokens: Vec<String>,
}

struct ClientRunStats {
    histograms: LatencyHistograms,
    draws_sent: u64,
    cursors_sent: u64,
    errors: u64,
}

/// Execute the configured loadtest and return the measured [`LoadtestReport`].
pub async fn run_loadtest(cfg: &LoadtestConfig) -> anyhow::Result<LoadtestReport> {
    let spawned = if cfg.spawn_local {
        Some(spawn_local_server(cfg).await?)
    } else {
        None
    };

    let http_url = spawned
        .as_ref()
        .map(|s| s.http_url.clone())
        .or_else(|| cfg.http_url.clone())
        .context("missing --http-url (or pass --spawn-local)")?;
    let ws_url = spawned
        .as_ref()
        .map(|s| s.ws_url.clone())
        .or_else(|| cfg.ws_url.clone())
        .unwrap_or_else(|| http_to_ws(&http_url));
    let metrics_url = spawned
        .as_ref()
        .map(|s| s.metrics_url.clone())
        .or_else(|| cfg.metrics_url.clone());
    let server_pid = spawned.as_ref().map(|s| s.pid).or(cfg.server_pid);

    let http = Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .context("build reqwest client")?;

    let run_tag = Uuid::new_v4().simple().to_string();
    let rooms = provision_rooms(&http, &http_url, cfg, &run_tag).await?;

    let (stop_tx, stop_rx) = watch::channel(false);
    let total_connections = cfg.rooms * cfg.clients_per_room;

    let handles = spawn_room_clients(&http, &http_url, &ws_url, &rooms, cfg, &stop_rx);

    let (samples, actual_duration_secs) = run_sampling_loop(
        &http,
        metrics_url.as_deref(),
        server_pid,
        cfg.rss_interval,
        cfg.duration,
        total_connections,
    )
    .await;
    let _ = stop_tx.send(true);

    let (mut merged, total_draws_sent, total_cursors_sent, client_errors) =
        collect_client_stats(handles).await?;

    // Optional 1 MiB reconnect resync benchmark.
    if cfg.resync_bytes > 0 {
        measure_resync_1mib(
            &http,
            &http_url,
            &ws_url,
            &run_tag,
            cfg.resync_bytes,
            &mut merged,
        )
        .await?;
    }

    // Scrape final server metrics after clients disconnect.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let post_scraped = if let Some(url) = &metrics_url {
        fetch_scraped_metrics(&http, url).await
    } else {
        None
    };

    let server_apply = post_scraped
        .as_ref()
        .and_then(ScrapedMetrics::server_apply_summary);
    let post_disconnect_rooms_active = post_scraped.as_ref().and_then(|m| m.rooms_active);
    let post_disconnect_connections_active =
        post_scraped.as_ref().and_then(|m| m.connections_active);

    let (initial_rss_mib, peak_rss_mib, final_rss_mib, rss_growth_pct) = summarize_rss(&samples);
    let rss_per_conn_kib = if total_connections > 0 {
        (peak_rss_mib * 1024.0) / total_connections as f64
    } else {
        0.0
    };

    Ok(LoadtestReport {
        rooms: cfg.rooms,
        clients_per_room: cfg.clients_per_room,
        total_connections,
        duration_secs: actual_duration_secs,
        draw_rate_per_sec: cfg.draw_rate_per_sec,
        cursor_rate_per_sec: cfg.cursor_rate_per_sec,
        draws_sent: total_draws_sent,
        cursors_sent: total_cursors_sent,
        client_errors,
        broadcast_latency: LatencySummary::from_hist(&merged.broadcast),
        cursor_latency: LatencySummary::from_hist(&merged.cursor),
        resync_latency: LatencySummary::from_hist(&merged.resync),
        server_apply,
        initial_rss_mib,
        peak_rss_mib,
        final_rss_mib,
        rss_growth_pct,
        rss_per_conn_kib,
        post_disconnect_rooms_active,
        post_disconnect_connections_active,
        samples,
    })
}

async fn spawn_local_server(cfg: &LoadtestConfig) -> anyhow::Result<SpawnedServer> {
    let database_url = cfg
        .database_url
        .clone()
        .or_else(|| std::env::var("DATABASE_URL").ok())
        .context("DATABASE_URL is required for --spawn-local")?;

    let jwks = LocalJwksServer::start().await?;
    let http_port = reserve_free_port().await?;
    let metrics_port = reserve_free_port().await?;
    let http_bind = format!("127.0.0.1:{http_port}");
    let metrics_bind = format!("127.0.0.1:{metrics_port}");

    let bin = resolve_server_bin(cfg.server_bin.as_ref());

    let child = Command::new(&bin)
        .env("DATABASE_URL", &database_url)
        .env("HTTP_BIND", &http_bind)
        .env("METRICS_BIND", &metrics_bind)
        .env("CLERK_JWKS_URL", jwks.jwks_url())
        .env("CLERK_ISSUER", TEST_ISSUER)
        .env("CLERK_AUTHORIZED_PARTIES", TEST_AZP)
        .env("ALLOWED_ORIGINS", TEST_AZP)
        .env("MAX_CONNECTIONS_PER_IP", "10000")
        .env("MAX_CONNECTIONS_PER_ROOM", "200")
        .env("LOG_FORMAT", "json")
        .env("RUST_LOG", "warn")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawn {}", bin.display()))?;

    let pid = child.id();
    let http_url = format!("http://{http_bind}");
    let ws_url = format!("ws://{http_bind}");
    let metrics_url = format!("http://{metrics_bind}/metrics");

    let mut spawned = SpawnedServer {
        child,
        _jwks: jwks,
        http_url: http_url.clone(),
        ws_url,
        metrics_url,
        pid,
    };

    let client = Client::builder().timeout(Duration::from_secs(2)).build()?;
    let ready_url = format!("{http_url}/readyz");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = spawned.child.try_wait()? {
            bail!("local inkroom-server exited early with {status}");
        }
        if let Ok(resp) = client.get(&ready_url).send().await
            && resp.status().is_success()
        {
            break;
        }
        if Instant::now() >= deadline {
            bail!("timed out waiting for local inkroom-server /readyz");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    Ok(spawned)
}

async fn reserve_free_port() -> anyhow::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr: SocketAddr = listener.local_addr()?;
    Ok(addr.port())
}

fn resolve_server_bin(explicit: Option<&PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path.clone();
    }
    let release = PathBuf::from("target/release/inkroom-server");
    if release.exists() {
        return release;
    }
    let debug = PathBuf::from("target/debug/inkroom-server");
    if debug.exists() {
        return debug;
    }
    PathBuf::from("inkroom-server")
}

async fn provision_rooms(
    http: &Client,
    http_url: &str,
    cfg: &LoadtestConfig,
    run_tag: &str,
) -> anyhow::Result<Vec<RoomProvision>> {
    let mut rooms = Vec::with_capacity(cfg.rooms);
    let mut owner_subs = Vec::with_capacity(cfg.rooms);

    // Ensure owner users exist, then upgrade them to Pro if > 3 clients/room.
    let mut owner_tokens = Vec::with_capacity(cfg.rooms);
    for r in 0..cfg.rooms {
        let sub = format!("lt_{run_tag}_r{r}_owner");
        let token = mint_jwt(&sub, &format!("LT Owner {r}"))?;
        let _: MeResponse = get_me(http, http_url, &token).await?;
        owner_subs.push(sub);
        owner_tokens.push(token);
    }

    if cfg.clients_per_room > 3
        && let Some(db_url) = &cfg.database_url
    {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(db_url)
            .await
            .context("connect to DATABASE_URL to set loadtest owner plans")?;
        let pattern = format!("lt_{run_tag}_%");
        sqlx::query("UPDATE users SET plan = 'pro' WHERE clerk_user_id LIKE $1")
            .bind(&pattern)
            .execute(&pool)
            .await
            .context("upgrade loadtest owner users to pro")?;
        pool.close().await;
    }

    for (r, owner_token) in owner_tokens.into_iter().enumerate() {
        let board_resp = http
            .post(format!("{http_url}/api/v1/boards"))
            .bearer_auth(&owner_token)
            .json(&json!({ "title": format!("Loadtest Room {r}") }))
            .send()
            .await
            .context("create board")?;
        if !board_resp.status().is_success() {
            let status = board_resp.status();
            let text = board_resp.text().await.unwrap_or_default();
            bail!("POST /api/v1/boards failed ({status}): {text}");
        }
        let board: BoardResponse = board_resp.json().await?;

        let mut tokens = Vec::with_capacity(cfg.clients_per_room);
        tokens.push(owner_token.clone());

        for c in 1..cfg.clients_per_room {
            let sub = format!("lt_{run_tag}_r{r}_c{c}");
            let token = mint_jwt(&sub, &format!("LT Client {r}-{c}"))?;
            let me = get_me(http, http_url, &token).await?;

            let add_resp = http
                .put(format!(
                    "{http_url}/api/v1/boards/{}/members/{}",
                    board.id, me.id
                ))
                .bearer_auth(&owner_token)
                .json(&json!({ "role": "editor" }))
                .send()
                .await
                .context("add board member")?;
            if !add_resp.status().is_success() {
                let status = add_resp.status();
                let text = add_resp.text().await.unwrap_or_default();
                bail!("PUT /members failed ({status}): {text}");
            }
            tokens.push(token);
        }

        rooms.push(RoomProvision {
            board_id: board.id,
            client_tokens: tokens,
        });
    }

    Ok(rooms)
}

async fn get_me(http: &Client, http_url: &str, token: &str) -> anyhow::Result<MeResponse> {
    let resp = http
        .get(format!("{http_url}/api/v1/me"))
        .bearer_auth(token)
        .send()
        .await
        .context("GET /api/v1/me")?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        bail!("GET /api/v1/me failed ({status}): {text}");
    }
    Ok(resp.json().await?)
}

async fn fetch_ws_ticket(
    http: &Client,
    http_url: &str,
    board_id: &str,
    token: &str,
) -> anyhow::Result<String> {
    let resp = http
        .post(format!("{http_url}/api/v1/boards/{board_id}/ws-ticket"))
        .bearer_auth(token)
        .send()
        .await
        .context("POST /ws-ticket")?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        bail!("POST /ws-ticket failed ({status}): {text}");
    }
    let body: TicketResponse = resp.json().await?;
    Ok(body.ticket)
}

async fn connect_ws(
    http: &Client,
    http_url: &str,
    ws_url: &str,
    board_id: &str,
    token: &str,
) -> anyhow::Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
> {
    let ticket = fetch_ws_ticket(http, http_url, board_id, token).await?;
    let url = format!("{ws_url}/ws/boards/{board_id}?ticket={ticket}");
    let mut req = url.into_client_request()?;
    req.headers_mut()
        .insert("Origin", TEST_AZP.parse().context("parse origin header")?);
    let (stream, _) = connect_async(req).await.context("WS connect_async")?;
    Ok(stream)
}

#[allow(clippy::too_many_arguments)]
async fn run_client(
    http: &Client,
    http_url: &str,
    ws_url: &str,
    board_id: &str,
    token: &str,
    client_idx: u16,
    draw_rate: f64,
    cursor_rate: f64,
    draw_sent: SentMap,
    cursor_sent: SentMap,
    mut stop_rx: watch::Receiver<bool>,
) -> anyhow::Result<ClientRunStats> {
    let ws = connect_ws(http, http_url, ws_url, board_id, token).await?;
    let (mut ws_tx, mut ws_rx) = ws.split();

    let histograms = Arc::new(Mutex::new(LatencyHistograms::new()?));
    let doc = Doc::new();
    let objects: MapRef = doc.get_or_insert_map("objects");

    attach_draw_observer(&objects, client_idx, &draw_sent, &histograms);

    let sv = {
        let txn = doc.transact();
        txn.state_vector().encode_v1()
    };
    let step1 = Frame::SyncStep1(Bytes::from(sv)).encode(DEFAULT_MAX_FRAME_BYTES)?;
    ws_tx.send(WsMsg::Binary(step1)).await?;

    let mut draw_interval = rate_interval(draw_rate);
    let mut cursor_interval = rate_interval(cursor_rate);
    let mut draw_seq: u16 = 0;
    let mut cursor_seq: u16 = 0;
    let mut draw_count = 0u64;
    let mut cursor_count = 0u64;
    let mut errors = 0u64;

    loop {
        if *stop_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() {
                    break;
                }
            }
            _ = draw_interval.tick(), if draw_rate > 0.0 => {
                draw_seq = draw_seq.wrapping_add(1);
                let frame = build_draw_frame(&doc, &objects, client_idx, draw_seq, &draw_sent)?;
                if ws_tx.send(WsMsg::Binary(frame)).await.is_err() {
                    errors += 1;
                    break;
                }
                draw_count += 1;
            }
            _ = cursor_interval.tick(), if cursor_rate > 0.0 => {
                cursor_seq = cursor_seq.wrapping_add(1);
                let frame = build_cursor_frame(client_idx, cursor_seq, &cursor_sent)?;
                if ws_tx.send(WsMsg::Binary(frame)).await.is_err() {
                    errors += 1;
                    break;
                }
                cursor_count += 1;
            }
            msg = ws_rx.next() => {
                match msg {
                    Some(Ok(WsMsg::Binary(raw))) => {
                        if let Some(reply) = handle_inbound_frame(&raw, &doc, client_idx, &cursor_sent, &histograms) {
                            let _ = ws_tx.send(WsMsg::Binary(reply)).await;
                        }
                    }
                    Some(Ok(WsMsg::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => {
                        errors += 1;
                        break;
                    }
                }
            }
        }
    }

    let _ = ws_tx.close().await;

    let extracted = {
        let mut h = LatencyHistograms::new()?;
        if let Ok(guard) = histograms.lock() {
            h.merge_from(&guard);
        }
        h
    };

    Ok(ClientRunStats {
        histograms: extracted,
        draws_sent: draw_count,
        cursors_sent: cursor_count,
        errors,
    })
}

async fn run_sampling_loop(
    http: &Client,
    metrics_url: Option<&str>,
    server_pid: Option<u32>,
    rss_interval: Duration,
    duration: Duration,
    total_connections: usize,
) -> (Vec<RssSample>, f64) {
    let ramp_wait = Duration::from_millis((total_connections as u64 * 2).min(3_000));
    tokio::time::sleep(ramp_wait).await;

    let load_start = Instant::now();
    let mut samples = Vec::new();
    let mut sample_interval = tokio::time::interval(rss_interval);
    sample_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let deadline = tokio::time::sleep(duration);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            () = &mut deadline => break,
            _ = sample_interval.tick() => {
                samples.push(
                    collect_sample(http, metrics_url, server_pid, load_start.elapsed().as_secs_f64()).await,
                );
            }
        }
    }

    samples.push(
        collect_sample(
            http,
            metrics_url,
            server_pid,
            load_start.elapsed().as_secs_f64(),
        )
        .await,
    );
    (samples, load_start.elapsed().as_secs_f64())
}

fn build_draw_frame(
    doc: &Doc,
    objects: &MapRef,
    client_idx: u16,
    draw_seq: u16,
    draw_sent: &SentMap,
) -> anyhow::Result<Bytes> {
    let slot = draw_seq % 50;
    let key = format!("lt_{client_idx}_{slot}");
    let val = format!("{client_idx}:{draw_seq}");

    let before_sv = {
        let txn = doc.transact();
        txn.state_vector()
    };
    {
        let mut txn = doc.transact_mut();
        objects.insert(&mut txn, key, val);
    }
    let update_bytes = {
        let txn = doc.transact();
        txn.encode_diff_v1(&before_sv)
    };
    if let Ok(mut g) = draw_sent.lock() {
        g.insert((client_idx, draw_seq), Instant::now());
    }
    Ok(Frame::Update(Bytes::from(update_bytes)).encode(DEFAULT_MAX_FRAME_BYTES)?)
}

fn build_cursor_frame(
    client_idx: u16,
    cursor_seq: u16,
    cursor_sent: &SentMap,
) -> anyhow::Result<Bytes> {
    let tag = (u32::from(client_idx) << 16) | u32::from(cursor_seq);
    if let Ok(mut g) = cursor_sent.lock() {
        g.insert((client_idx, cursor_seq), Instant::now());
    }
    Ok(Frame::PresenceLocal(PresenceLocal {
        client_seq: u64::from(cursor_seq),
        x: f32::from(client_idx),
        y: f32::from(cursor_seq),
        tool: 1,
        selection_hash: tag,
    })
    .encode(DEFAULT_MAX_FRAME_BYTES)?)
}

fn handle_inbound_frame(
    raw: &Bytes,
    doc: &Doc,
    client_idx: u16,
    cursor_sent: &SentMap,
    histograms: &Arc<Mutex<LatencyHistograms>>,
) -> Option<Bytes> {
    let frame = Frame::decode(raw, DEFAULT_MAX_FRAME_BYTES).ok()?;
    match frame {
        Frame::SyncStep1(sv_bytes) => {
            let remote_sv = StateVector::decode_v1(&sv_bytes).ok()?;
            let diff = {
                let txn = doc.transact();
                txn.encode_diff_v1(&remote_sv)
            };
            Frame::SyncStep2(Bytes::from(diff))
                .encode(DEFAULT_MAX_FRAME_BYTES)
                .ok()
        }
        Frame::SyncStep2(u) | Frame::Update(u) => {
            if let Ok(update) = Update::decode_v1(&u) {
                let mut txn = doc.transact_mut();
                let _ = txn.apply_update(update);
            }
            None
        }
        Frame::PresenceBatch(batch) => {
            for c in batch.cursors {
                let sender = (c.selection_hash >> 16) as u16;
                let seq = (c.selection_hash & 0xFFFF) as u16;
                if sender != client_idx && c.selection_hash != 0 {
                    let sent_at = cursor_sent
                        .lock()
                        .ok()
                        .and_then(|g| g.get(&(sender, seq)).copied());
                    if let Some(t0) = sent_at
                        && let Ok(mut h) = histograms.lock()
                    {
                        h.record_cursor_us(t0.elapsed().as_micros() as u64);
                    }
                }
            }
            None
        }
        Frame::Control(_)
        | Frame::LiveStroke(_)
        | Frame::PresenceLocal(_)
        | Frame::ControlAck(_) => None,
    }
}

fn spawn_room_clients(
    http: &Client,
    http_url: &str,
    ws_url: &str,
    rooms: &[RoomProvision],
    cfg: &LoadtestConfig,
    stop_rx: &watch::Receiver<bool>,
) -> Vec<tokio::task::JoinHandle<anyhow::Result<ClientRunStats>>> {
    let total_connections = cfg.rooms * cfg.clients_per_room;
    let mut handles = Vec::with_capacity(total_connections);
    for (room_idx, room) in rooms.iter().enumerate() {
        let draw_sent: SentMap = Arc::new(Mutex::new(HashMap::new()));
        let cursor_sent: SentMap = Arc::new(Mutex::new(HashMap::new()));

        for (client_idx, token) in room.client_tokens.iter().enumerate() {
            let client_http = http.clone();
            let client_http_url = http_url.to_owned();
            let client_ws_url = ws_url.to_owned();
            let board_id = room.board_id.clone();
            let token = token.clone();
            let draw_sent = Arc::clone(&draw_sent);
            let cursor_sent = Arc::clone(&cursor_sent);
            let stop_rx = stop_rx.clone();
            let draw_rate = cfg.draw_rate_per_sec;
            let cursor_rate = cfg.cursor_rate_per_sec;
            let stagger =
                Duration::from_millis(((room_idx * cfg.clients_per_room + client_idx) as u64) * 2);

            handles.push(tokio::spawn(async move {
                if !stagger.is_zero() {
                    tokio::time::sleep(stagger).await;
                }
                run_client(
                    &client_http,
                    &client_http_url,
                    &client_ws_url,
                    &board_id,
                    &token,
                    client_idx as u16,
                    draw_rate,
                    cursor_rate,
                    draw_sent,
                    cursor_sent,
                    stop_rx,
                )
                .await
            }));
        }
    }
    handles
}

async fn collect_client_stats(
    handles: Vec<tokio::task::JoinHandle<anyhow::Result<ClientRunStats>>>,
) -> anyhow::Result<(LatencyHistograms, u64, u64, u64)> {
    let mut merged = LatencyHistograms::new()?;
    let mut draws_sent = 0u64;
    let mut cursors_sent = 0u64;
    let mut client_errors = 0u64;

    for handle in handles {
        match handle.await {
            Ok(Ok(stats)) => {
                merged.merge_from(&stats.histograms);
                draws_sent += stats.draws_sent;
                cursors_sent += stats.cursors_sent;
                client_errors += stats.errors;
            }
            Ok(Err(_)) | Err(_) => {
                client_errors += 1;
            }
        }
    }
    Ok((merged, draws_sent, cursors_sent, client_errors))
}

fn attach_draw_observer(
    objects: &MapRef,
    client_idx: u16,
    draw_sent: &SentMap,
    histograms: &Arc<Mutex<LatencyHistograms>>,
) {
    let hist_obs = Arc::clone(histograms);
    let draw_sent_obs = Arc::clone(draw_sent);
    objects.observe(0u32, move |txn, event| {
        for change in event.keys(txn).values() {
            let val = match change {
                EntryChange::Inserted(v) | EntryChange::Updated(_, v) => v,
                EntryChange::Removed(_) => continue,
            };
            if let yrs::Out::Any(Any::String(s)) = val
                && let Some((sender_str, seq_str)) = s.split_once(':')
                && let (Ok(sender), Ok(seq)) = (sender_str.parse::<u16>(), seq_str.parse::<u16>())
                && sender != client_idx
            {
                let sent_at = draw_sent_obs
                    .lock()
                    .ok()
                    .and_then(|g| g.get(&(sender, seq)).copied());
                if let Some(t0) = sent_at
                    && let Ok(mut h) = hist_obs.lock()
                {
                    h.record_broadcast_us(t0.elapsed().as_micros() as u64);
                }
            }
        }
    });
}

fn rate_interval(rate_per_sec: f64) -> tokio::time::Interval {
    let period = if rate_per_sec > 0.0 {
        Duration::from_secs_f64((1.0 / rate_per_sec).max(0.001))
    } else {
        Duration::from_secs(3600)
    };
    let mut interval = tokio::time::interval(period);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    interval
}

async fn measure_resync_1mib(
    http: &Client,
    http_url: &str,
    ws_url: &str,
    run_tag: &str,
    target_bytes: usize,
    histograms: &mut LatencyHistograms,
) -> anyhow::Result<()> {
    let sub = format!("lt_{run_tag}_resync");
    let token = mint_jwt(&sub, "LT Resync")?;
    let _ = get_me(http, http_url, &token).await?;

    let board_resp = http
        .post(format!("{http_url}/api/v1/boards"))
        .bearer_auth(&token)
        .json(&json!({ "title": "Loadtest Resync 1MiB" }))
        .send()
        .await?;
    if !board_resp.status().is_success() {
        let status = board_resp.status();
        let text = board_resp.text().await.unwrap_or_default();
        bail!("resync POST /api/v1/boards failed ({status}): {text}");
    }
    let board: BoardResponse = board_resp.json().await?;

    // Populate ~1 MiB of Yjs state in bounded chunks.
    let ws = connect_ws(http, http_url, ws_url, &board.id, &token).await?;
    let (mut tx, mut rx) = ws.split();
    let doc = Doc::new();
    let objects = doc.get_or_insert_map("objects");

    let effective_target = target_bytes.min(DEFAULT_MAX_FRAME_BYTES.saturating_sub(32_768));
    let payload_chunk = "x".repeat(1024);
    let mut idx = 0usize;
    loop {
        let sv_before = {
            let t = doc.transact();
            t.state_vector()
        };
        {
            let mut t = doc.transact_mut();
            for _ in 0..16 {
                objects.insert(&mut t, format!("r_{idx}"), payload_chunk.as_str());
                idx += 1;
            }
        }
        let diff = {
            let t = doc.transact();
            t.encode_diff_v1(&sv_before)
        };
        let frame = Frame::Update(Bytes::from(diff)).encode(DEFAULT_MAX_FRAME_BYTES)?;
        tx.send(WsMsg::Binary(frame)).await?;

        let total_size = {
            let t = doc.transact();
            t.encode_state_as_update_v1(&StateVector::default()).len()
        };
        if total_size >= effective_target || idx >= 1900 {
            break;
        }
    }
    // Give server a moment to apply the final batch.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let _ = tx.close().await;
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(msg)) = rx.next().await {
            if matches!(msg, WsMsg::Close(_)) {
                break;
            }
        }
    })
    .await;
    drop(tx);
    drop(rx);

    // Measure 5 reconnect resyncs.
    for _ in 0..5 {
        let t0 = Instant::now();
        let ws = connect_ws(http, http_url, ws_url, &board.id, &token).await?;
        let (mut tx, mut rx) = ws.split();
        let fresh_doc = Doc::new();
        let empty_sv = StateVector::default().encode_v1();
        let step1 = Frame::SyncStep1(Bytes::from(empty_sv)).encode(DEFAULT_MAX_FRAME_BYTES)?;
        tx.send(WsMsg::Binary(step1)).await?;

        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(Ok(WsMsg::Binary(raw))) = rx.next().await {
                if let Ok(Frame::SyncStep2(diff)) = Frame::decode(&raw, DEFAULT_MAX_FRAME_BYTES) {
                    if let Ok(update) = Update::decode_v1(&diff) {
                        let mut txn = fresh_doc.transact_mut();
                        let _ = txn.apply_update(update);
                    }
                    histograms.record_resync_us(t0.elapsed().as_micros() as u64);
                    break;
                }
            }
        })
        .await;
        let _ = tx.close().await;
    }

    Ok(())
}

async fn collect_sample(
    http: &Client,
    metrics_url: Option<&str>,
    server_pid: Option<u32>,
    elapsed_secs: f64,
) -> RssSample {
    let scraped = if let Some(url) = metrics_url {
        fetch_scraped_metrics(http, url).await
    } else {
        None
    };
    let rss_bytes = scraped
        .as_ref()
        .and_then(|m| m.rss_bytes)
        .or_else(|| server_pid.and_then(read_proc_rss_bytes))
        .unwrap_or(0);

    RssSample {
        elapsed_secs,
        rss_bytes,
        rooms_active: scraped.as_ref().and_then(|m| m.rooms_active),
        connections_active: scraped.as_ref().and_then(|m| m.connections_active),
        ws_frames_in_total: scraped.as_ref().map(|m| m.ws_frames_in_total),
        ws_frames_out_total: scraped.as_ref().map(|m| m.ws_frames_out_total),
        ws_dropped_lossy_total: scraped.as_ref().and_then(|m| m.ws_dropped_lossy_total),
        ws_backpressure_disconnects_total: scraped
            .as_ref()
            .and_then(|m| m.ws_backpressure_disconnects_total),
    }
}

async fn fetch_scraped_metrics(http: &Client, url: &str) -> Option<ScrapedMetrics> {
    let resp = http.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().await.ok()?;
    Some(ScrapedMetrics::parse(&text))
}

fn summarize_rss(samples: &[RssSample]) -> (f64, f64, f64, f64) {
    let non_zero: Vec<u64> = samples
        .iter()
        .map(|s| s.rss_bytes)
        .filter(|&b| b > 0)
        .collect();
    let Some(&first) = non_zero.first() else {
        return (0.0, 0.0, 0.0, 0.0);
    };
    let &last = non_zero.last().unwrap_or(&first);
    let peak = non_zero.iter().copied().max().unwrap_or(first);
    let to_mib = |b: u64| b as f64 / (1024.0 * 1024.0);
    let growth_pct = if first > 0 {
        ((last as f64 - first as f64) / first as f64) * 100.0
    } else {
        0.0
    };
    (to_mib(first), to_mib(peak), to_mib(last), growth_pct)
}

fn http_to_ws(http_url: &str) -> String {
    if let Some(rest) = http_url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = http_url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        http_url.to_owned()
    }
}
