# Phase 1: data foundation

## Purpose

Trading research is only trustworthy when every historical decision can be reconstructed from the
information that was available at that moment. This phase converts the dashboard's current storage
into a canonical, versioned, query-efficient research dataset without replacing the operational raw
logs.

The raw event log remains the source of truth. Columnar research files are derived artifacts that
can be rebuilt deterministically.

## Canonical storage layout

Use a single configured data root and keep four logical layers:

```text
data/
  raw/          append-only exchange payloads and local receive metadata
  canonical/    normalized typed events with stable schemas
  features/     causal point-in-time feature tables
  experiments/  immutable manifests, predictions, fills, and reports
```

Partition high-volume tables by venue, market, symbol, event type, UTC date, and optionally hour.
Parquet is the preferred canonical and feature format because column pruning, predicate pushdown,
compression, and schema inspection are useful for repeated time-series research. JSONL can remain
the operational ingestion format where it is already reliable.

## Required event metadata

Every canonical observation must include enough information to establish ordering and quality:

| Field | Meaning |
| --- | --- |
| `schema_version` | Version of the canonical record, independent of the WebSocket protocol version |
| `venue` and `market` | For example, Binance spot or Binance USD-margined perpetual |
| `symbol` | Exchange symbol without assuming that all tables contain BTCUSDT |
| `event_type` | Trade, depth delta, book ticker, kline, OI, funding, liquidation, or account event |
| `exchange_time` | Exchange-assigned event time in normalized UTC nanoseconds or milliseconds |
| `receive_time` | Local monotonic/wall-clock receive time used to estimate feed delay |
| `sequence` | Exchange update or trade identifier when one exists |
| `source` | Live stream, exchange REST history, local replay, or another explicit provenance |
| `quality_flags` | Gap, stale, reconstructed, duplicate, out-of-order, or unavailable state |
| `payload` | Typed, unit-documented event fields |

One timestamp unit must be chosen for each canonical schema and encoded in metadata. Existing
seconds and milliseconds must never be inferred from magnitude inside strategy code.

## Data sources to retain or add

### Retain and normalize

- spot and perpetual trades;
- one-minute spot and perpetual klines;
- spot and perpetual best bid/ask;
- spot depth snapshots and sequenced deltas;
- open-interest samples;
- Bitstamp BTC/USD observations used by USD Premium;
- perpetual liquidation events;
- completed minute metrics and their field-level provenance;
- volume-profile aggregate trades.

### Add before strategy evaluation

- perpetual depth snapshots and deltas, not only best bid/ask;
- mark price, index price, and current funding rate;
- historical funding payments/rates;
- exchange symbol filters and trading status;
- the operator's actual maker/taker commission schedule;
- server time and clock-offset samples;
- user/account order, fill, balance, margin, and position events in paper/live-capable builds.

For short-horizon research, calculate order-book liquidity and imbalance at multiple narrow bands
such as 5, 10, 25, and 50 basis points. The dashboard's current 5% spot book-balance range is useful
market context but too broad to stand alone as a fill or near-term microstructure feature.

## Deterministic transformations

The canonicalizer must:

1. parse a versioned source record;
2. normalize timestamps, decimal precision, side semantics, and units;
3. reject or quarantine invalid numeric and sequence state;
4. deduplicate using an event-specific stable key;
5. preserve the original source and quality flags;
6. write atomically partitioned output;
7. emit a manifest containing row counts, bounds, gaps, checksums, and code/configuration version.

Rerunning the same canonicalizer version over the same raw inputs must produce logically identical
records and manifests.

## Data-quality reports

Generate an automated report for each UTC day and research interval containing:

- first and last exchange and receive timestamps;
- event and unique-event counts;
- missing, duplicate, reordered, and invalid records;
- depth sequence gaps and resynchronization intervals;
- clock offset and receive-latency percentiles;
- unavailable or stale minutes per metric and provenance source;
- cross-source candle and trade-volume reconciliation;
- schema versions and code revision;
- partitions and checksums included in the report.

Unavailable observations must remain unavailable. Imputation is a model choice and must never be
performed silently by the canonical storage layer.

## Retention and recovery

- Raw records are append-only and immutable after their partition closes.
- Canonical and feature files are rebuildable and versioned rather than edited in place.
- A retention policy must be based on measured ingest volume and available disk, with alerts well
  before capacity is exhausted.
- Backups must include raw logs, schema definitions, manifests, experiment metadata, execution
  ledgers, and configuration—but never plaintext secrets.
- Restoration must be tested on a clean temporary data root.

## Phase acceptance gate

Phase 1 is complete when a multi-day recorded interval can be canonicalized twice with equivalent
manifests, replayed in exchange-time order, and audited without unexplained gaps, unit ambiguity, or
multiple active data roots.
