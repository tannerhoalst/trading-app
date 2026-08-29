# Metrics Correctness Audit

This document summarizes metric sources, update cadence, and known caveats.

## System metrics
- memory_usage_bytes: derived from `sys_info::mem_info()` on each metrics tick.
- cpu_usage_percent: Linux uses `/proc/stat` deltas. Non-Linux uses `sysinfo`
  global CPU usage. First sample is discarded.
- disk_usage_bytes: computed via `DataStorage::dir_size_bytes()` every metrics
  tick (10s by default) and cached in `MetricsCollector`.

## Storage metrics
- storage_queue_depth: channel depth + pending writes from the writer thread.
- storage_queue_drops_total: incremented when writer queue is full.
- storage_queue_drops_total and storage_queue_depth are updated both by the
  producer (enqueue path) and writer thread (flush path).

## WebSocket metrics
- websocket_messages_total: incremented on each received message.
- websocket_send_timeouts_total: incremented when outbound send times out.
- websocket_lag_disconnects_total: incremented when lag thresholds disconnect a
  client.

## API metrics
- api_requests_total/api_errors_total: recorded per request with endpoint +
  status tags.
- api_request_duration: milliseconds per request.

## Aggregate open-interest metrics
- `aggregate_open_interest_btc{venue="all"}` is the transmitted BTC-normalized total.
- `aggregate_open_interest_btc{venue="..."}` exposes the latest normalized contribution from
  Binance, Bybit, OKX, Bitget, MEXC, and Hyperliquid so the total can be reconciled directly.
- `aggregate_open_interest_age_seconds{venue="..."}` and
  `aggregate_open_interest_fresh{venue="..."}` expose freshness independently for every venue.
- `aggregate_open_interest_updates_total{venue="...",status="accepted|rejected"}` records parser
  and ordering outcomes. Rejected observations are invalid or older than the latest accepted
  observation and never change the aggregate.
- `aggregate_venue_coverage{leg="open_interest"}` is the number of fresh OI contributors. A healthy
  six-venue deployment reports `6`.

## Known gaps and follow-ups
- Metrics are sampled on a fixed interval; spikes between ticks can be missed.
- Network and disk IO latency histograms are not yet captured.
- Per-symbol metrics are not exposed (single-symbol focus today).
