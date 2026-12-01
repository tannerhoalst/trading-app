# Bitcoin Market Observatory

Bitcoin Market Observatory is a Rust **aggregate market-data collector** and live dashboard. It combines public feeds from Binance, Bybit, OKX, Hyperliquid, Kraken, and Coinbase so you can follow how much trading is taking place across venues, how many futures contracts are open, and how funding changes as the price moves.

![Five-minute BTC dashboard with price and volatility bands above aggregate open interest, tape speed, and funding rate](docs/images/btc-dashboard.png)

*BTC on December 1, 2026. Each price candle represents five minutes on Binance perpetual futures.*

## Reading the chart

- **Rolling Deviation Bands.** The dashed gray lines widen as prices across the five perpetual markets vary more over time. They sit 1.25 and 2.5 weighted standard deviations above and below the volume-weighted average price over the last 1,440 candles (five days in this view).
- **Open Interest.** The white line shows the total BTC in outstanding perpetual contracts across those five venues. Each venue’s contracts are converted to BTC before summing. The background turns red when that total is unusually high relative to its own recent history and cyan when it is unusually low.
- **Tape Speed.** The orange line counts trades reported by six spot feeds and five perpetual feeds in each candle. The **background** shows the rolling z-score of **perpetual CVD minus spot CVD**. Cumulative volume delta (CVD) adds the dollar value of buyer-initiated trades and subtracts seller-initiated trades. Red means the difference is more than one standard deviation above its 1,440-candle mean, cyan means more than one below, and the range in between stays unshaded.
- **Funding Rate.** The bottom line combines the perpetual venues’ estimated funding rates. The collector converts each rate to an eight-hour equivalent and weights it by that venue’s open interest. Green means longs pay shorts on average, and red means shorts pay longs.

## How it works

- **Normalize exchange feeds.** Rust adapters convert quantities to common units and track freshness for each feed. Coinbase contributes spot trades. Binance, Bybit, OKX, Hyperliquid, and Kraken supply both spot and perpetual data. The collector publishes aggregate open interest only when all five perpetual venues have fresh readings. [Exchange adapters](backend/src/exchanges/) · [Indicator definitions](docs/indicators.md)
- **Recover missing history.** The collector saves minute revisions locally and checks historical observations after a disconnect. For example, a Binance open-interest sample can arrive in the following hour’s archive. The backfill assigns it to its exchange timestamp and republishes the affected candles. [Historical backfill](backend/src/history/backfill/)
- **Reconstruct the order book.** For BTC, the collector combines a Binance depth snapshot with sequenced updates to track bids and asks. A sequence gap triggers a fresh snapshot. Enable **Chart settings → Order book / order flow** to inspect depth and flow alongside price. [Order-book implementation](backend/src/orderbook/) · [Chart guide](docs/order-book.md)
- **Publish chart updates.** A server-side worker computes indicators from committed minutes. WebSocket clients share the results for each timeframe, and the Svelte dashboard draws incremental updates on canvas. [Feature engine](packages/market-features/) · [Chart renderer](frontend/src/lib/chart/)

## Run the dashboard

If the collector already serves the compiled frontend, open the [local dashboard](http://127.0.0.1:3000/).

For development on Linux, install Rust 1.89+, Node.js 22.17+ on the 22.x line or Node.js 24+, npm, Bash, and `setsid`. From the repository root, run

```bash
npm ci --prefix frontend
./scripts/dev.sh
```

Open <http://127.0.0.1:5173/>. The first launch builds the Rust backend. Press `Ctrl+C` to stop the development services.

**Exchange connectivity.** Some venues restrict access by region. Binance’s global endpoints can be unavailable from U.S. connections. Check each venue’s eligibility rules and, if you use a VPN, the region of its exit IP. An unavailable feed can leave gaps in indicators that require all five perpetual venues. [Binance’s regional access policy](https://www.binance.com/en/blog/leadership/1942426221780409327)

The default service collects BTC with the browser closed and stores history in `trade_data/`. To collect Ethena as well, add `ENAUSDT` to `collection.instruments` and restart the service. [Configuration](backend/config.toml) · [Backend guide](backend/README.md) · [Raspberry Pi setup](RASPBERRY_PI_SETUP.md)
