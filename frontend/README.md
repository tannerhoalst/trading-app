# Dashboard

SvelteKit client for the Bitcoin Market Observatory, with a custom canvas chart.
Use Node.js 22.13+ or 24+.

```bash
npm ci
npm run check
npm run lint
npm test
npm run build
npx playwright install chromium
npm run test:browser
npm run dev
```

`npm run build` writes the static production site to `build/`. Browser tests use that build and
start a local preview server on port 4173. They mock the market WebSocket, so no exchange access,
API credentials, or running backend is required. Chromium tests cover normal and high-DPI screens.
CI runs component/type checks, lint, unit tests, the build, and browser tests.

By default, the client connects to WebSocket port `3001` on the same hostname that served the
page. Override that behavior with `VITE_WS_URL`; see `.env.example`.

## Structure and ownership

| Directory                    | Responsibility                                                                                 |
| ---------------------------- | ---------------------------------------------------------------------------------------------- |
| `src/lib/market/`            | Transport, feature publication validation, revision ordering and display state                 |
| `src/lib/indicators/`        | Display color mappings and validation helpers                                                  |
| `src/lib/chart/core/`        | Chart controller, derived display series, viewport, scales, panel layout and render scheduling |
| `src/lib/chart/renderers/`   | Canvas drawing for candles, axes, overlays and indicator panels                                |
| `src/lib/chart/interaction/` | Pan, zoom, crosshair and pointer handling                                                      |
| `src/lib/components/chart/`  | Svelte container, toolbar, connection status and lifecycle                                     |
| `src/lib/shared/`            | General number formatting, timestamp normalization and trading-session utilities               |

`MarketDataClient` owns the socket and reconnect timer through idle, connecting, connected,
retry-wait, and stopped states. Only the current state's callbacks may report status, deliver data,
or schedule another connection. Stopping invalidates queued socket events and timer callbacks;
an explicit `connect()` starts a new connection. Consumer callbacks may stop or replace a connection
without allowing the old transition to continue. `protocol.js` validates the wire envelope.
`MarketDataStore` accepts complete computed feature bars and revisioned patches for the selected timeframe. `ChartController` applies these to the renderer. `DataSeries`
is a derived display buffer: it must not independently merge server snapshots or interpret wire data.

Feature snapshots replace display values atomically. Patches require the exact preceding revision,
publisher epoch and feature artifact; missed revisions cause reconnection for a new snapshot.
Subscription IDs reject old timeframe outputs. Display history is bounded to fourteen days. The
server retains nineteen days plus five minutes for hidden price/trade-flow warmup and performs all
feature execution before clipping. The browser has no live-precedence merge or calculation fallback.
The CVD background uses the population z-score of cumulative perp-minus-spot quote delta over
1,440 candles of the selected timeframe, including the forming candle. It uses available paired
deltas immediately; missing pairs stay unavailable and flat windows score zero. Higher timeframes
may have fewer than 1,440 observations in retained history.

The background is transparent for `abs(z) <= 1`. Beyond that, red indicates above-mean imbalance
and cyan below-mean imbalance. With `s = max(0, abs(z) - 1)`, opacity is `0.5 * s / (1 + s)`:
25% at |z|=2, about 33% at |z|=3, approaching 50% without a hard cap. It is not divided by the
largest z-score or rescaled to the visible viewport. The server computes snapshots before
clipping hidden history; `OpenInterestCvdRenderer` consumes them. `CvdBackground` blends mapped
colors between centers and adds black stops at the +/-1 thresholds. Future candles do not recolor
past snapshots, but historical input corrections can. See the
[complete CVD definition](../docs/indicators.md#aggregate-cvd) for formulas and edge cases.

Server corrections replace complete computed bars, including dependent rolling values and overlays.
The browser replaces these values and preserves viewport anchors.
The combined Open Interest/CVD, Tape Speed, and Funding Rate
panels (top to bottom) have separate renderer modules, with shared axis drawing. Open Interest
uses a one-physical-pixel white line over the CVD background. It plots verified interval closes,
breaks at unavailable samples, and scales to visible closes; OHLC remains in the data model.

The viewport follows live data until the user pans. While browsing history, timestamp anchors keep
the view stable when older history arrives or retention removes old candles. Double-click returns
to live; Shift-double-click restores the default recent view. Viewport changes recalculate the price
scale immediately and refresh the crosshair after chart rendering. A ResizeObserver tracks container
changes, including status banners, alongside window/DPI resize handling.

`market/types.d.ts` describes normalized bars and chart updates. The new store uses checked JSDoc;
Svelte component and JavaScript diagnostics run through `svelte-check`. Extend these contracts when
adding fields instead of introducing another independent wire-to-chart conversion.

The header selects BTCUSDT or ENAUSDT (Ethena). A switch closes the old connection, clears chart
and indicator state, preserves the selected timeframe and settings, and connects with `?symbol=`.
The protocol identity must match before market data is accepted. ENA price labels use five decimals.
Adding another asset requires backend venue mappings, independent storage and verified history
coverage as well as a frontend market entry.

Tape Speed uses the restored `TapeSpeedRenderer`, with only its original white line changed to
orange (`#ff9900`). It plots combined trade counts per candle with a zero-based axis, grouped
integer labels, missing-data gaps, and a one-physical-pixel trace. Premium data remains available
in the store but is not displayed as a pane.

The backend contract is WebSocket schema 18. After the protocol handshake the controller subscribes
to a timeframe; the server publishes revisioned feature snapshots and patches. The store validates
subscription IDs, epochs, revisions, bounds, and overlay indices, then replaces display values
atomically. It performs no aggregation or indicator execution. The server owns rolling bands, CVD,
sequential VWAP, session ranges, and historical corrections. Profiles are already server-produced.
Rendering, colors, zoom, axes, cursor calculations and viewport anchoring remain local.

Numerical execution lives in `packages/market-features` and runs in the backend-supervised Node
worker and training/replay consumers. Tests import this engine directly; browser fixtures calculate
server outputs in the Node test process. The production UI has an ownership regression test that
rejects feature-engine imports and calculation fallbacks. See the
[publication contract](../docs/research-data-contract.md#server-feature-publication).
