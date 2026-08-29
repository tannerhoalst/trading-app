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
| Binance | Spot streams allow 5 incoming client control messages/s, 1024 streams/connection, and 300 connection attempts/5 min/IP. REST request weights are product and endpoint specific. | Existing connection manager uses exponential backoff; two combined market-stream connections stay far below stream/message limits. REST calls pass through conservative per-endpoint limiters. |
| Bybit | At most 500 connections/5 min per WebSocket domain; Spot accepts at most 10 subscription args/request; heartbeat recommended every 20s. | One Spot and one Linear connection, one subscription message each, 20s heartbeat, reconnect floor 1s plus exponential backoff. |
| OKX | At most 3 connection requests/s/IP and 480 subscribe/unsubscribe/login requests/hour/connection; ping must be sent before 30s of inactivity. | One connection, one three-argument subscription, 20s heartbeat, reconnect floor 1s plus exponential backoff. |
| Bitget | At most 10 client messages/s/connection, 240 subscriptions/hour/connection, up to 1000 channels (50 recommended), ping every 30s. | One connection, one three-argument subscription, 25s heartbeat, reconnect floor 1s plus exponential backoff. |
| MEXC | Spot permits 100 client messages/s and 30 streams/connection; Futures supports application ping/pong and publishes the ticker once per second. | One Spot stream and one Futures connection, at most two one-shot subscription messages, 15–20s heartbeat, reconnect floor 1s plus exponential backoff. |
| Hyperliquid | 10 active WebSocket connections, 30 new connections/min/IP, 1000 subscriptions, and 2000 client messages/min across connections; REST has 1200 weight/min/IP. | One connection, three subscriptions, application ping every 30s, 2.5s reconnect floor (24/min maximum before exponential backoff). Spot metadata is fetched once per process rather than on every reconnect. |

Official references:

- [Binance WebSocket stream limits](https://developers.binance.com/docs/binance-spot-api-docs/web-socket-streams)
- [Binance REST limits](https://developers.binance.com/en/docs/products/spot/rest-api)
- [Bybit rate limits](https://bybit-exchange.github.io/docs/v5/rate-limit) and [WebSocket connection rules](https://bybit-exchange.github.io/docs/v5/ws/connect)
- [OKX API/WebSocket limits](https://www.okx.com/docs-v5/en/)
- [Bitget WebSocket limits](https://www.bitget.com/api-doc/classic/quickStart/websocket-intro)
- [MEXC Spot API and WebSocket limits](https://mexcdevelop.github.io/apidocs/spot_v3_en/) and [Futures WebSocket protocol](https://mexcdevelop.github.io/apidocs/contract_v1_en/)
- [Hyperliquid rate limits](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/rate-limits-and-user-limits) and [heartbeat rules](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/websocket/timeouts-and-heartbeats)

If an exchange changes a published limit, update both this table and the corresponding policy in
`backend/src/websocket/aggregate.rs`. Keep configured limits conservative; they are safety ceilings,
not throughput targets.
