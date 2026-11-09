# Exchange public-data rate-limit policy

The backend uses one long-lived public WebSocket connection per required market/domain and sends
subscriptions only once after connecting. A venue-specific heartbeat keeps each connection alive.
After an unstable disconnect, connection attempts use exponential backoff from the larger of the
configured base delay and the venue floor, capped by `aggregation.max_reconnect_delay_ms`. The
delay resets only after `aggregation.reconnect_reset_after_secs` of stable operation.

These policies were checked against the exchanges' official public API documentation on
2026-08-29. Exchange limits are independent and must not be treated as interchangeable.

| Venue | Published rule relevant to this application | Backend policy |
| --- | --- | --- |
| Binance | Spot streams allow 5 incoming client control messages/s, 1024 streams/connection, and 300 connection attempts/5 min/IP. REST request weights are product and endpoint specific. | Existing connection manager uses exponential backoff; two combined market-stream connections plus a liquidation connection stay far below stream/message limits. REST calls pass through conservative per-endpoint limiters. |
| Bybit | At most 500 connections/5 min per WebSocket domain; Spot accepts at most 10 subscription args/request; heartbeat recommended every 20s. | One Spot and two Linear connections (trades/ticker and liquidations), one subscription message each, 20s heartbeat, reconnect floor 1s plus exponential backoff. |
| OKX | At most 3 connection requests/s/IP and 480 subscribe/unsubscribe/login requests/hour/connection; ping must be sent before 30s of inactivity. | Two connections (trades/OI and liquidations), one subscription message on each, 20s heartbeat, reconnect floor 1s plus exponential backoff. |
| Hyperliquid | 10 active WebSocket connections, 30 new connections/min/IP, 1000 subscriptions, and 2000 client messages/min across connections; REST has 1200 weight/min/IP. | One connection, three subscriptions, application ping every 30s, 2.5s reconnect floor (24/min maximum before exponential backoff). Spot metadata is fetched once per process rather than on every reconnect. |

Premium collectors poll every five seconds per venue/market: one Binance, one Bybit, two concurrent
OKX, and one Hyperliquid metadata/context request. Requests time out after ten seconds,
missed timer ticks are skipped, and price pairs expire after 60 seconds. OI weights reuse existing
collectors. Legacy internal funding collectors poll once per 60 seconds per venue: two Binance REST requests, one Bybit,
one OKX, and one Hyperliquid metadata/context request. Each poll has a 10-second request timeout;
failed polls do not trigger rapid retries, and estimates expire after three minutes. Liquidation
connections use 20-second heartbeats and exponential reconnect delays from 1 to 60 seconds.
OI weights come from the existing live OI collectors, without additional funding-weight REST calls.
OKX contract metadata is loaded before liquidation subscription to normalize contract sizes.

Indicator backfill has separate shared budgets for Binance REST and CryptoHFTData (one request
every 1.2 seconds each). Official Bybit and OKX daily trade downloads each use one request every
500 ms, including OKX file discovery and retries. OKX documents 5 discovery requests per 2 seconds;
the backend deliberately stays below that. These archive routes were checked on 2026-11-08.
Official HTTP 429/5xx responses allow one immediate retry with bounded `Retry-After` delay; other errors,
invalid files, or missing days move to hourly fallback and are reconsidered after the daily-cache TTL.
Official backoff releases the selected-chart slot. CryptoHFTData 429/5xx responses instead defer
the job to the queue without an inline retry. A shared provider cooldown honors `Retry-After`
(seconds or HTTP date), with a 15-minute minimum; other feeds and charts can use released capacity.
Every request checks chart selection again after throttling. Recent eligible hours preempt older
jobs at request boundaries. Official hourly caches revalidate after 24 hours, provisional Bybit/OKX
hours after one hour, and other fallback inputs after six hours.

Official references:

- [Binance WebSocket stream limits](https://developers.binance.com/docs/binance-spot-api-docs/web-socket-streams)
- [Binance REST limits](https://developers.binance.com/en/docs/products/spot/rest-api)
- [Bybit rate limits](https://bybit-exchange.github.io/docs/v5/rate-limit) and [WebSocket connection rules](https://bybit-exchange.github.io/docs/v5/ws/connect)
- [OKX API/WebSocket limits](https://www.okx.com/docs-v5/en/)
- [Hyperliquid rate limits](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/rate-limits-and-user-limits) and [heartbeat rules](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/websocket/timeouts-and-heartbeats)

If an exchange changes a published limit, update both this table and the corresponding policy in
`backend/src/ingestion/live.rs`. Keep configured limits conservative; they are safety ceilings,
not throughput targets.
