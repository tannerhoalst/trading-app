# Strategy status

The repository currently implements a market-observation terminal, not an automated execution
strategy.

Active data products:

- Binance perpetual OHLCV price candles for the selected BTCUSDT or ENAUSDT chart
- aggregate base-asset open interest, displayed as a thin white line
- aggregate perpetual and spot cumulative volume delta, with a rolling z-score imbalance background
  behind Open Interest (transparent within +/-1; brightness gradually approaches 50%)
- rolling deviation bands with outer-band wick-extreme anchored VWAPs
- aggregate open-interest profile
- OI-weighted funding rate, normalized to eight hours
- OI-weighted mark–index premium, displayed as percent
- reported selected-market perpetual liquidations per candle (retained data; no chart pane)

Trade-based, funding, and premium aggregates use Binance, Bybit, OKX, and Hyperliquid subject to freshness,
validation, and venue-specific connection/rate policies. Liquidations use Binance, Bybit, and OKX;
Hyperliquid market-wide liquidation data is unavailable through its standard public WebSocket. No order placement, account access,
position management, or live trading is implemented.

The lower panes are Open Interest, Premium Index, and Funding Rate, in that order.
Only the selected chart collects live data and downloads history.

See [indicators.md](./indicators.md) for definitions and
[exchange-rate-limits.md](./exchange-rate-limits.md) for venue policy notes.
