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

## Known gaps and follow-ups
- Metrics are sampled on a fixed interval; spikes between ticks can be missed.
- Network and disk IO latency histograms are not yet captured.
- Per-symbol metrics are not exposed (single-symbol focus today).

