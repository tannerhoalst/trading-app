# Strategy status

The repository currently implements a market-observation terminal, not an automated execution
strategy.

Active data products:

- Binance BTCUSDT perpetual OHLCV price candles
- aggregate BTC open interest
- aggregate perpetual and spot cumulative volume delta
- rolling deviation bands
- aggregate open-interest profile
- OI-weighted funding rate, normalized to eight hours
- OI-weighted mark–index premium, displayed as percent
- reported BTC perpetual liquidations per candle

Trade-based, funding, and premium aggregates use Binance, Bybit, OKX, and Hyperliquid subject to freshness,
validation, and venue-specific connection/rate policies. Liquidations use Binance, Bybit, and OKX;
Hyperliquid market-wide liquidation data is unavailable through its standard public WebSocket. No order placement, account access,
position management, or live trading is implemented.

See [indicators.md](./indicators.md) for definitions and
[exchange-rate-limits.md](./exchange-rate-limits.md) for venue policy notes.
