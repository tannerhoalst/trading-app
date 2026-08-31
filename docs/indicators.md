# Active indicators

The terminal displays four lower panes plus two optional price-chart overlays. All market-data
indicators aggregate Binance, Bybit, OKX, Bitget, MEXC, and Hyperliquid when fresh venue data is
available.

## Aggregate open interest

Open interest is normalized to BTC before summing fresh perpetual-market observations. Venues with
stale or invalid observations are excluded. OI uses a longer freshness window than prices because
it is a slowly changing level feed; a quiet venue must not look like an instantaneous closure of all
its contracts. The pane displays the latest aggregate BTC value.

## Aggregate perpetual CVD

Each perpetual trade contributes signed quote notional:

`signed_notional = price × BTC quantity × (buyer initiated ? +1 : -1)`

The weekly-session cumulative sum resets at the configured session anchor. Binance continues to own
the displayed OHLC candle; trades from every venue contribute to CVD.
The pane draws the cumulative level as zero-based bars with a line connecting their closes. Bar
color represents the cumulative sign: teal above zero and red below zero. Bar opacity increases
with the absolute cumulative magnitude relative to the visible range. Line-segment color represents
the individual chart interval: teal when CVD increased from the preceding interval and red when it
decreased. Bar height and the signed axis value remain the cumulative total since the weekly reset,
not the volume delta of the individual candle.

## Aggregate spot CVD

Spot CVD uses the same signed-quote-notional definition over spot trades from all supported venues.
It shares the weekly reset boundary with perpetual CVD.

## Aggregate perpetual premium

The spot reference is a trailing volume-weighted price across fresh spot trades. Each venue's
perpetual basis is weighted by that venue's fresh BTC open interest. The transmitted value is:

`basis_bps = (OI-weighted perpetual price / spot VWAP - 1) × 10,000`

The chart converts basis points to percent. A positive value means perpetuals trade above spot and
is drawn upward in red. A negative value means perpetuals trade below spot and is drawn downward in
green. The visible scale uses the actual high and low, so zero is not forced to the center.

## Aggregate deviation bands

Anchored VWAP and variance use quote-notional-weighted perpetual trades from all supported venues.
Only completed minute moments enter the displayed bands. The outer bands use the configured
multiplier and the inner bands sit halfway between VWAP and each outer band.

## Aggregate open-interest profile

The profile bins changes in aggregate BTC open interest at the contemporaneous OI-weighted
perpetual price. Contributor-set changes rebase the profile so venue freshness changes cannot create
false open-interest activity. The point of control and value area use absolute OI activity.

## Historical availability

Binance closed perpetual klines provide price history. Aggregate CVD, premium, open interest,
deviation bands, and the profile begin where aggregate observations are available. Every completed
aggregate minute is persisted and restored on restart; a late startup snapshot is merged with live
updates instead of replacing them. Missing observations from before the multi-venue collector ran
remain unavailable rather than being reconstructed from OHLC candles or labelled as multi-venue.
