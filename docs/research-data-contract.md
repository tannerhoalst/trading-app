# Collector journals and feature publication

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
A writer lock prevents simultaneous owners. Startup validates the full chain, rejects interior
corruption, and truncates only an incomplete final record. Recent identities and active trade
buckets are rebuilt after restart; downtime coverage remains incomplete. Journal write/fsync failure
fails the owning service and prevents new acknowledged publications. A sudden crash can lose
unacknowledged inputs. This is not a zero-loss guarantee for upstream traffic or failed hardware.

Journals are retained rather than automatically deleted. Monitor disk usage and back up/partition
storage before capacity is exhausted. Full-chain startup verification is linear in retained history;
measure recovery time as data grows. Collection fails closed when durable storage is unavailable.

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
and stale inputs.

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
