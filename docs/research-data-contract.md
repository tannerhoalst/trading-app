# Research data contract (version 2)

Collection defaults to a BTC service. Browser connections only select what to display. The backend
runs BTC feeds, polling, and historical recovery with every chart closed. Configure `[collection]`
with `mode = "service"` and `instruments = ["BTCUSDT"]`; `--collect BTCUSDT,ENAUSDT` overrides the
subscriptions. `markets` is the separate display allowlist. Unsupported, duplicate, or empty service
subscriptions fail validation. Restart to change subscriptions. `--collection-mode on_demand` opts
into the earlier chart-driven lifecycle and is unsuitable for autonomous consumers.
`GET /api/collection` reports subscriptions and durable progress; market-specific routes use
`/api/markets/BTCUSDT/collection`.

## Storage and durability

Each market root has two append-only schema-2 journals (legacy records remain readable):

- `research/six-venues/events`: normalized trades from Binance, Bybit, OKX, Hyperliquid, Coinbase (spot only), and Kraken; OI, perpetual
  prices, funding observations, and explicit gap/disconnect events. Records retain instrument,
  venue/market, trade identity, exchange and receive timestamps, sequence, and chained SHA-256
  checksums. Duplicate deliveries remain visible; the builder deduplicates them. Quantities are
  base assets, prices are quote currency, and funding rates are fractions per eight hours.
- `research/six-venues/minutes`: full canonical minute replacements, reasons, and the raw journal's durable
  upper watermark. Live, OI/funding, baseline, price-bootstrap, and archive corrections share a
  serialized publication fence.

Legacy compact trade files retain their format. They do **not** acquire identities or historical
receive times retroactively. The common journal is the new research input contract. Existing minute
caches become available at import time. Old data supports corrected-history research, but cannot
establish what a former bot knew before journaling began.

Queues hold at most 8,192 commands; writers group up to 256 commands, fsync before acknowledging,
and rotate at 64 MiB. Minute publication fences preceding raw writes, then fsyncs its revision.
The raw watermark is an upper bound on committed inputs, not an exact applied-input cursor.
Reproduce feature decisions from the minute revision cursor. Raw records support audit and future
event-level replay; this release does not recreate every original network frame, heartbeat,
scheduling interleaving, or exchange event that was never received.

A writer lock prevents simultaneous owners. Startup validates the full chain, rejects interior
corruption, and truncates only an incomplete final record. Recent identities and active trade
buckets are rebuilt after restart; downtime coverage remains incomplete. Journal write/fsync failure
fails the owning service and prevents new acknowledged publications. A sudden crash can lose
unacknowledged inputs. This is not a zero-loss guarantee for upstream traffic or failed hardware.

Journals are retained rather than automatically deleted. Monitor disk usage and back up/partition
storage before capacity is exhausted. Full-chain startup verification is linear in retained history;
measure recovery time as data grows. Collection fails closed when durable storage is unavailable.

## Knowledge time and immutable datasets

All timing fields use Unix milliseconds. `received_at_ms` is local receipt; `appended_at_ms`
is the append timestamp. It is never treated as durable availability. After the data fsync completes,
the writer appends a hash-chained `commit` marker with `durable_at_ms`, then fsyncs the marker before
acknowledging. Readers expose only certified batches and derive each record's `durable_at_ms` from
its marker. This timestamp certifies **data durability**, not consumer delivery. Publication occurs
later. Snapshots stop at complete commit boundaries; streaming clients wait for the marker even
when a batch crosses revision pages. Clock rollback cannot move journal knowledge time backwards.

On migration or crash recovery, an unmarked tail is certified at recovery time. Schema-1 append
timestamps cannot prove historical durability and are not reinterpreted as such. Existing immutable
schema-1 exports retain their bundled engine. Back up journals with the old writer stopped before
this coordinated upgrade. An old binary cannot read new commit markers; rollback requires restoring
that backup in a separate root, preserving the new journals for audit. Stored minute `candle_open_time` uses
Unix **seconds**; chart/feature bars use milliseconds. Sequence breaks equal-time ties. APIs expose
captured committed prefixes. Decisions must retain both wall-clock time and exact cursor/hash.

```text
GET /api/research/as-of?at_ms=1794145500000&from_ms=1794059100000&to_ms=1794145500000
GET /api/research/as-of?...&through_sequence=1234
GET /api/research/revisions?after=1234&limit=16
```

As-of queries fold replacements in knowledge order and filter the event-time range (maximum 31 days).
They never use the mutable corrected chart cache. Responses pin symbol, schemas, availability
watermark, cursor, chain hash, and feature artifact hash. Revision pages reject cursors beyond the
journal and cap at 64 records. Consumers reject gaps or unexpected chains. Each market permits two
concurrent research scans; overload returns 429. These scans are a research interface, not an
exchange execution latency API.

Export from a stopped collector or a quiescent restored backup:

```bash
target/release/backend dataset /path/to/market-root BTCUSDT AS_OF_MS FROM_MS TO_MS /path/to/datasets [THROUGH_SEQUENCE]
```

Export obtains the writer lock. The directory is the SHA-256 of `snapshot.json`; `manifest.json`
pins the cursor, chain hash, count, schemas, backend version, and feature source hash. Existing
versions cannot be overwritten. Files are fsynced and installed without replacement. Exact feature
sources and the CLI are bundled in `features/`. Back up both journals, the release binary/config,
and datasets while the collector is stopped. Restore into a separate root and validate before use.
Never assume a copy of a moving journal tree is a consistent backup.

## Shared features

`packages/market-features` owns timeframe aggregation, rolling volume bands, rolling CVD, OI
validation, funding normalization, perpetual volume-weighted bands, and U.S. session ranges. A Rust-supervised Node
worker executes this package on the server; training and replay use the same source. The browser
consumes computed values and owns only rendering, colors, axes, zoom, and cursor geometry. Schema 2 enforces `minute-window-v1`: 27,365 minute slots, anchored to the input cutoff minute,
including the forming minute slot. The lower bound is inclusive and the upper bound exclusive.
Constructor inputs, replay, snapshots, and the publisher use this policy; custom retention is rejected.
Features are calculated before chart clipping. Aggregate completeness checks every expected minute,
including trailing observations when a candle closes by time.

```bash
node DATASET/features/cli.mjs snapshot DATASET /path/to/features 5m
node packages/market-features/cli.mjs follow http://127.0.0.1:3000/api/markets/BTCUSDT /path/to/decisions 5m
```

The CLI checks the pinned feature hash and records the Node version. `follow` saves compact immutable
closed-bar decision inputs and stops on API errors, identity/sequence gaps, or artifact mismatch.
An eventual execution controller must supervise it and check decision freshness. `FeatureEngine`
keeps bounded current state; `decisionFromSnapshot` handles pinned datasets; `replayDecision`
reconstructs each training decision from its own availability prefix.

Future exchange-time rows and unfinished bars are excluded from decisions. Corrections may change a
new decision, but cannot mutate an old saved snapshot. Do not slice an end-of-day corrected chart and call that point-in-time training data. Tests cover future
rows, later corrections, immutable prior decisions, cursor errors, and chart/headless feature parity.
Model training, labels, execution simulation, order/account state, and hard risk controls remain
separate work.

## Server feature publication

The service publishes the default **5m** view once per second even without a browser. Other supported
views (1m, 15m, 30m, 1h, 4h, 1d) are computed while subscribed. Each initialized market owns one
worker; clients of the same view share its output. Price inputs retain 27,365 minutes, including
warmup; charts display fourteen days. Unused view caches are released. Minute updates enter this
publisher only after their journal commit is fsynced. Inputs coalesce by minute; failures cannot
backpressure exchange collection through a worker queue.

The backend embeds and materializes the exact feature artifact under
`research/feature-runtime/<sha256>/`. **Node 22.13+ or 24+ is a runtime dependency**, including on
headless deployments. `TRADING_NODE_BINARY` can select an absolute Node executable. The worker uses
bounded JSONL pipes, a 512 MiB V8 heap limit, a ten-second response deadline, and supervised restart
with full reseeding. This is not a 512 MiB process RSS guarantee. Worker failure marks
`feature_publisher` unhealthy and invalidates cached outputs while collection continues.
Metrics include `feature_publish_seconds` and `feature_worker_restarts_total`.

`GET /api/markets/BTCUSDT/research/features?timeframe=5m` requires decision eligibility by default.
It returns 503 with diagnostic reasons for stale or incomplete inputs. `require_eligible=false`
explicitly requests diagnostic/chart output; it does not authorize trading. `complete-inputs-v2`
requires current source candles, fresh evidence for all six spot feeds and five perpetual/OI/funding feeds,
complete price/trade/OI/funding coverage, finalized trades, and 1,440 complete contiguous feature
observations. Long timeframes without sufficient retained warmup remain ineligible. Eligibility is
checked again at API delivery and by `bindDecision` at actual decision time. Feed evidence is durable
and bound to the minute cursor; a restarted raw collector must observe feeds again.

Publications distinguish `input_cutoff_ms`, `durable_available_at_ms`, `feature_ready_at_ms`,
`published_at_ms`, and API `served_at_ms`. `decision_time_ms` stays null until a consumer receives and
accepts a publication; `bindDecision(publication, Date.now())` rejects backdating, expired publications,
and stale inputs. Persist that exact envelope before acting. Historical feature calculation is not
proof of an actual historical publication or decision. Use recorded publications/decisions when
modelling live latency; do not stamp a replay result with an invented earlier decision time.

To reproduce numerical output, pin the artifact and Node runtime and query `as-of` using
`input_cutoff_ms`, `through_sequence`, and `input_from_ms`. The endpoint is a current-state cache,
not an immutable log of every published feature; the future execution controller must persist its
actual decision envelopes. The CLI saves immutable research inputs with a null decision time.

WebSocket **schema 19** / feature stream **2** requires a coordinated backend/frontend release. After `protocol`, send
`{"type":"subscribe_features","timeframe":"5m","subscription_id":1}`. A timeframe change increments
the subscription ID on the same connection. `feature_snapshot` replaces the display; `feature_delta`
upserts complete display rows and removes listed timestamps. `display-columns-v4` projects only
rendered fields into compact arrays; `wire.js` defines the codec. Full research vectors preserve all
fields and precision. Ordinary patches preserve untouched row objects, series arrays and viewport
state; only structural changes rebuild the time index. Publications carry publisher epoch, revision, source identity and subscription ID. Clients that negotiate compact overlays can reuse unchanged U.S. session ranges. A delta is
valid only against its exact `base_revision`, epoch and artifact. The server sends a full snapshot
when a client misses a watch update; the browser rejects gaps and reconnects. Stale subscription
outputs cannot contaminate a rapid A/B/A switch. `feature_status: waiting` displays publisher
unavailability. Raw candle/history/CVD/funding messages are no longer chart inputs. Profiles and
system status retain their own channel. No browser calculation fallback is permitted. A 15-second feature inactivity deadline reconnects
silent connections even if unrelated control messages continue; stale market inputs display a delayed
status. Sends, including initial profiles, time out after five seconds. At most 32 chart sockets are
admitted per process; excess connections receive 503. Watch channels coalesce lagging publications.

Forming candles remain visible. The separate decision vector contains closed candles only. Chart
history can reflect later corrections; it must never be substituted for a
saved point-in-time decision. Clipping happens after feature execution, so hidden warmup observations
remain effective in the visible window.

## Operational evidence

`artifacts/acceptance/criteria.json` fixes targets: zero acknowledged loss after process crash, zero
checksum/sequence errors, no acknowledgements after disk failure, identical restored snapshots,
and receive-to-durable-commit p99 below one second. The service loopback test forces exchange closes
and chart switches. Isolated fault fixtures exercise SIGKILL, disk-full, torn tails, and corruption.

```bash
cargo test --workspace --all-features --locked
node --test packages/market-features/tests/*.test.js
python3 scripts/test_collection_soak.py
python3 scripts/collection_soak.py --seconds 600 --backend-pid COLLECTOR_PID --output logs/acceptance/NEW-smoke
python3 scripts/collection_soak.py --seconds 86400 --backend-pid COLLECTOR_PID --output logs/acceptance/NEW-extended
```

Release and observation reports record measured results. A short smoke run does not satisfy the
24-hour extended-soak gate. Venue coverage remains separate from local storage durability; a
writable journal does not establish complete exchange coverage.

The schema-2 evidence is in `artifacts/feature-publisher-v2/`. The load test uses four responsive
clients and two TCP peers that stop reading, with an 8 MiB snapshot limit, five-second responsive
publication age limit, continuing collection progress, and less than 384 MiB backend RSS growth.
These are measured workload limits, not a claim about arbitrary client counts or Raspberry Pi capacity.
A new 24-hour observation is required after deploying this artifact; an older release's soak cannot
satisfy that gate.

The previous coordinated release is `server-features-v2.2`; its binary, feature hash, test counts and
measured results are recorded in `artifacts/feature-publisher-v2/summary.json`. Initial load and
cold-cache failures are retained alongside passing reruns. The publisher now retains serialized
chart rows rather than repeatedly cloning nested JSON trees. Replay coalesces revisions within
a durable batch, so migration prefixes do not accumulate every intermediate row in memory.
The sustained monitors pin the collector PID, process start time, binary identity and feature hash.
Its extended observation was invalidated: a 50,579-second wall-clock sampling gap advanced the
monotonic timer by only 6.135 seconds. The evidence is retained in
`artifacts/binance-recovery/previous-soak-invalidated.json`. It does not establish continuous collection.

The replacement monitor always checks source freshness and all 24 required durable feed observations,
including their connected state. Publication age is limited to three seconds; source and feed ages
are limited to 120 seconds, recalculated at observation time from the input cutoff. Recomputing stale
inputs cannot pass. Each feed must pass every sample. These limits measure collection health;
coverage, finalization and warmup remain separate decision requirements. Reports include the latest
candle coverage, eligibility reasons, eligible sample count, and a separate `decision_ready` result.
Use `--require-eligible` to make decision eligibility mandatory in every sample. The decision API
continues to return HTTP 503 for ineligible inputs.

Sampling is every five seconds, with a maximum gap of 15 seconds and maximum discrepancy of two
seconds between wall, monotonic and suspend-aware clocks. Linux `CLOCK_BOOTTIME` measures elapsed
duration across suspension; any excessive sampling gap still invalidates the entire observation.
Backward clock movement also fails. Every sample and an atomic report are persisted immediately;
later healthy samples never erase a failure. A running, interrupted, or failed run cannot satisfy
the extended-soak gate. Each run requires a new output directory and records its monitor hash,
criteria, feature artifact and collector identity. A fresh uninterrupted 24-hour run is required
for `binance-recovery-v3`; inspect its report before claiming acceptance.

Binance heartbeat state now belongs to each socket and uses monotonic deadlines with matched pong
payloads. An outstanding ping cannot be overwritten to extend its deadline. Both trade stream loops
are exercised against a mock exchange that stops answering heartbeats with a fourteen-hour trade
gap, then resumes on replacement sockets. An unrecoverable REST gap remains incomplete while live
collection resumes; no recovery watermark is advanced for an unfetched interval.

Recovery release evidence is in `artifacts/binance-recovery/summary.json`: 204 backend tests and
14 monitor tests passed. The 600-second live smoke run passed all 121 samples across all 16 feeds,
with zero Binance pong timeouts and a maximum observed receipt-to-commit p99 of about 32 ms.
A separate monitor deliberately paused for 16 seconds correctly failed its sampling-gap gate.
The new 24-hour observation is recorded in `logs/acceptance/binance-recovery-v3-extended/report.json`;
its completion remains pending. The smoke run had no decision-eligible samples, so it establishes
collection health within the measured limits, not readiness for autonomous execution.
