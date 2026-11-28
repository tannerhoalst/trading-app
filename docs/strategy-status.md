# Strategy status

The repository currently implements a market-observation terminal, not an automated execution
strategy.

Active data products:

- Binance perpetual OHLCV price candles for the selected BTCUSDT or ENAUSDT chart
- aggregate base-asset open interest, displayed as zero-centered change candles over a closing-OI z-score background
- aggregate perpetual and spot cumulative volume delta, with a rolling z-score imbalance background
  behind Tape Speed (transparent within +/-1; brightness gradually approaches 50%)
- rolling deviation bands weighted by perpetual volume across all six configured venues
- aggregate open-interest profile
- OI-weighted funding rate, normalized to eight hours
- combined spot/perpetual trade counts per candle, displayed as the orange Tape Speed line

Trade-based and funding aggregates use Binance, Bybit, OKX, and Hyperliquid subject to freshness,
validation, and venue-specific connection/rate policies. Premium Index and liquidation collection
have been removed. No order placement, account access,
position management, or live trading is implemented.

The lower panes are Open Interest, Tape Speed, and Funding Rate, in that order.
Only the selected chart collects live data and downloads history.

See [indicators.md](./indicators.md) for definitions and
[exchange-rate-limits.md](./exchange-rate-limits.md) for venue policy notes.
