# Dashboard

SvelteKit client for the Bitcoin Market Observatory. It renders backend WebSocket events with a
custom canvas chart and aggregates the canonical one-minute series into larger timeframes.

```bash
npm ci
npm run lint
npm test
npm run dev
```

`npm run build` writes a static production site to `build/`, suitable for any static web server.

By default, the client connects to WebSocket port `3001` on the same hostname that served the
page. Override that behavior with `VITE_WS_URL`; see `.env.example`.

The UI is intentionally BTC-only because the collector is BTC-only. A symbol must not be added
to the selector until the backend owns a corresponding ingestion pipeline and message identity.
