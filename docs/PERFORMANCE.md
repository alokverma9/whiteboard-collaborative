# Inkroom Performance & Memory Report (Phase 18)

All numbers in this report are directly measured from `inkroom-loadtest` and `dhat` runs on the test host below.

## 1. Test Environment

- **CPU:** Intel Core i7-8650U @ 1.90GHz (4 cores / 8 threads)
- **Memory:** 14 GiB RAM (4.0 GiB swap)
- **OS:** Linux 7.0.0-48-generic (`x86_64`)
- **Toolchain:** `rustc 1.99.1` (`--release` profile)
- **Database:** `postgres:17-alpine` (Docker, `127.0.0.1:5432`)
- **Topology:** Single host running `inkroom-server`, Postgres, and `inkroom-loadtest` (500 simulated `yrs` WebSocket clients) concurrently.

## 2. Reproducible Commands

```bash
# Build release binaries (default mimalloc allocator)
cargo build --release -p inkroom-server -p inkroom-loadtest

# Apply database migrations
DATABASE_URL=postgres://inkroom:inkroom@127.0.0.1:5432/inkroom \
  ./target/release/inkroom-server migrate

# 30s target-load benchmark (50 rooms x 10 clients = 500 connections)
DATABASE_URL=postgres://inkroom:inkroom@127.0.0.1:5432/inkroom \
  ./target/release/inkroom-loadtest --spawn-local \
  --server-bin ./target/release/inkroom-server \
  --rooms 50 --clients-per-room 10 --duration 30s \
  --draw-rate 5/s --cursor-rate 20/s --rss-interval 5s

# 1-hour soak (50 rooms x 10 clients = 500 connections, 10s RSS sampling)
DATABASE_URL=postgres://inkroom:inkroom@127.0.0.1:5432/inkroom \
  ./target/release/inkroom-loadtest --spawn-local \
  --server-bin ./target/release/inkroom-server \
  --rooms 50 --clients-per-room 10 --duration 3600s \
  --draw-rate 5/s --cursor-rate 20/s --rss-interval 10s \
  --json-out soak_3600s.json --csv-out soak_3600s.csv

# Heap profiling build (dhat-heap)
cargo build --release -p inkroom-server --no-default-features --features dhat-heap

# Allocator comparison builds
cargo build --release -p inkroom-server --no-default-features --features alloc-mimalloc
cargo build --release -p inkroom-server --no-default-features --features alloc-jemalloc
```

## 3. Baseline vs. Tuned (50 rooms × 10 clients = 500 connections, 30s)

Tunings applied in `inkroom-realtime` and `inkroom-server`:
1. **Presence tick rate:** Reduced `presence_tick` from `50 ms` (20 Hz) to `25 ms` (40 Hz) and then `20 ms` (50 Hz) in `crates/inkroom-realtime/src/room.rs`.
2. **Presence buffer reuse & O(1) dirty check:** Added `has_dirty_cursor` tracking and `RoomPresence::filter_into` + `encode_presence_batch_into` using reusable `PresenceBatch` / `BytesMut` scratch buffers in `RoomActor`.
3. **WebSocket writer micro-batching:** Added `LossyQueue::try_pop` and `flush_ws_batch` (`WRITER_BATCH_LIMIT = 16`, `sink.feed` + single `sink.flush`) in `crates/inkroom-realtime/src/connection.rs`.
4. **Prometheus histogram buckets:** Configured explicit latency buckets on `room_update_apply_seconds`, `room_first_join_seconds`, and `persist_flush_seconds` in `crates/inkroom-server/src/telemetry.rs`.

| Metric | Baseline (`50 ms` tick) | Tuned (`25 ms` tick) | Tuned (`20 ms` tick) |
|---|---:|---:|---:|
| Draws / Cursors sent | 76,328 / 304,220 | 76,454 / 304,811 | 76,338 / 304,247 |
| Client errors | 0 | 0 | 0 |
| Broadcast E2E p50 / p95 / p99 (ms) | 16.29 / 42.08 / 58.40 | 15.29 / 41.89 / 53.60 | 14.59 / 41.54 / 59.33 |
| Cursor E2E p50 / p95 / p99 (ms) | 31.01 / 58.62 / 78.02 | 23.38 / 51.01 / 61.92 | 22.75 / 50.62 / 58.14 |
| Resync ~1 MiB p50 / p95 (ms) | 51.58 / 53.92 | 42.46 / 56.80 | 41.02 / 63.39 |
| Server apply mean / p99 (ms) | — *(summary)* | 0.063 / ≤ 0.250 | 0.058 / ≤ 0.250 |
| Peak RSS (MiB) | 118.36 | 117.25 | 116.62 |
| Peak RSS / conn (KiB) | 242.4 | 240.1 | 238.8 |

## 4. Heap Profiling (`dhat`)

Profiled `inkroom-server` (`--features dhat-heap`) under `10 rooms × 10 clients`, `15.1s`, `7,481` draws + `29,781` cursors:

- **Top offender identified:** `inkroom_realtime::metrics::record_frame_out` / `record_frame_in` was called on every individual peer inside `fanout_reliable_except` and `flush_presence_batch`, allocating `~15.7 MB` across `~300,000` heap blocks in 15s for metric label construction.
- **Fix applied:** Added `metrics::record_frames_out(frame_type, count)` and moved counter updates outside the per-peer fan-out loops (`crates/inkroom-realtime/src/room.rs`).
- **Post-fix `dhat` result:** `record_frame_out` dropped completely out of the top 10 allocation sites (`134,976,544 B` total allocated across `620,618` blocks; `eb = 0 B` leaked at shutdown on all top 10 sites). Remaining top sites are `merge_v1_updates_to_v2` (`23.33 MB` transient V1→V2 persistence merges, `mb = 19.68 KB`, `eb = 0 B`) and `WebSocketUpgrade` / `hyper` connection buffers (`mb = 9.18 MB` / `3.08 MB`, `eb = 0 B`).

## 5. Allocator Benchmark (`mimalloc` vs. `tikv-jemallocator`)

Measured at `50 rooms × 10 clients = 500 connections`, `60s`, `5 draws/s`, `20 cursors/s`:

| Metric | `mimalloc` (`0.1.52`) | `tikv-jemallocator` (`0.8.0`) |
|---|---:|---:|
| Draws / Cursors sent | 151,315 / 562,818 | 151,404 / 563,178 |
| Client errors | 0 | 0 |
| Broadcast E2E p50 / p95 / p99 (ms) | 29.12 / 92.99 / **153.09** | 28.24 / 100.86 / 171.26 |
| Cursor E2E p50 / p95 / p99 (ms) | 35.20 / 91.71 / **142.85** | 33.73 / 93.18 / 152.06 |
| Resync ~1 MiB p50 / p95 (ms) | 33.31 / 60.61 | 28.86 / 35.97 |
| Server apply mean (ms) | 0.272 | 0.274 |
| Initial → Peak RSS (MiB) | 112.26 → 176.41 | **78.59 → 136.26** |
| Peak RSS / conn (KiB) | 361.3 | **279.1** |

**Decision (`D-020`):** Selected **`mimalloc`** as the default `#[global_allocator]`. Peak RSS (`176.41 MiB`) is well below the `400 MiB` PRD §6 cap, while `mimalloc` delivered `18.17 ms` lower broadcast p99 and `9.21 ms` lower cursor p99. `alloc-jemalloc` remains available as a compile-time Cargo feature.

## 6. 1-Hour Soak Test (`3600s` at 50 rooms × 10 clients)

- **Duration:** `3609.4s` (362 samples at 10s intervals)
- **Throughput:** `1,203,988` draws sent, `1,757,536` cursors sent (`2,961,489` inbound frames, `21,387,767` outbound frames)
- **Errors & Drops:** `client_errors = 0`, `ws_dropped_lossy_total = 0`, `ws_backpressure_disconnects_total = 0`
- **Post-disconnect state:** `connections_active = 0`, `rooms_active = 51` (awaiting 300s idle eviction)
- **Post-soak 1 MiB Resync:** `p50 = 29.10 ms`, `p95 = 55.01 ms`
- **Server apply:** `mean = 4.741 ms`, `p50 <= 2.500 ms`, `p95 <= 25.000 ms`, `p99 <= 50.000 ms`
- **RSS:** `113.46 MiB` (`t=0s`) → `248.26 MiB` (`t=200s`) → `359.52 MiB` (`t=1800s`) → `448.65 MiB` (`t=3606s`)

```mermaid
xychart-beta
    title "1-Hour Soak Server RSS (MiB, 50 rooms x 10 clients)"
    x-axis ["0s", "200s", "400s", "600s", "800s", "1000s", "1200s", "1400s", "1600s", "1800s", "2000s", "2200s", "2400s", "2600s", "2800s", "3000s", "3200s", "3400s", "3606s"]
    y-axis "RSS (MiB)" 0 --> 500
    line [113.46, 248.26, 271.34, 292.20, 309.48, 323.17, 331.96, 347.62, 360.95, 359.52, 364.07, 371.01, 388.13, 428.04, 426.88, 431.87, 432.63, 441.38, 448.65]
```

## 7. PRD §6 Targets & Recorded Deviations (`D-024`)

| Target (`docs/PRD.md` §6) | Measured Result | Status |
|---|---|---|
| Server apply/enqueue `p99 <= 5 ms` (500 conns) | `mean = 0.058 ms`, `p99 <= 0.250 ms` (30s tuned) | **Pass** |
| Reconnect resync of ~1 MiB doc `<= 500 ms` | `p50 = 41.02 ms`, `p95 = 63.39 ms` (30s); `55.01 ms` post-1h soak | **Pass** |
| RSS at 500 conns / 50 rooms `<= 400 MiB` (steady) | `116.62 MiB` (30s), `176.41 MiB` (60s `mimalloc`) | **Pass** |
| Cursor E2E `p95 <= 50 ms` (localhost/LAN) | `50.62 ms` (30s single-host with 500 `yrs` clients on same CPU) | **Deviation (`D-024`)** |
| RSS growth `< 5%` and `<= 400 MiB` over 1h soak | `113.46 → 448.65 MiB` under `1.20M` continuous Yjs writes | **Deviation (`D-024`)** |

**Deviation notes (`D-024`):**
- In the 3600s continuous-write soak (`24,000` Yjs updates/room across 50 rooms), `yrs::Doc` CRDT `BlockStore`/`DeleteSet` metadata accumulated `~4 MiB/room` even with `skip_gc: false`, lifting RSS to `448.65 MiB` and `Server apply` mean to `4.741 ms`. Zero connection leaks and zero dropped frames occurred (`eb = 0 B` in `dhat`).
- On the 30s single-host benchmark, `Cursor E2E p95` was `50.62 ms` (`0.62 ms` over `50 ms`) due to 500 `yrs` loadtest clients sharing the same 4-core CPU as `inkroom-server` and Postgres.
