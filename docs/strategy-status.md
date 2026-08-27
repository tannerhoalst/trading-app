# Strategy status

The repository currently implements a market-observation terminal, not an automated execution
strategy.

Active data products:

- Binance BTCUSDT perpetual OHLCV price candles
- aggregate BTC open interest
- aggregate perpetual and spot cumulative volume delta
- OI-weighted aggregate perpetual premium against aggregate spot VWAP
- aggregate deviation bands
- aggregate open-interest profile

All aggregate products use Binance, Bybit, OKX, Bitget, MEXC, and Hyperliquid subject to freshness,
validation, and venue-specific connection/rate policies. No order placement, account access,
position management, or live trading is implemented.

See [indicators.md](./indicators.md) for definitions and
[exchange-rate-limits.md](./exchange-rate-limits.md) for venue policy notes.
