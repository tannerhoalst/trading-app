use super::{candles::EnhancedCandlestickBuilder, trade_state::LATENESS_MS};
use crate::domain::{MarketKind, NormalizedTrade, Venue};

const START: u64 = 1_790_812_800_000;
fn trade(venue: Venue, time: u64, id: &str, price: f64) -> NormalizedTrade {
    NormalizedTrade {
        venue,
        market: MarketKind::Perpetual,
        timestamp_ms: time,
        id: Some(id.into()),
        count: 1,
        price,
        quantity_base: 1.0,
        is_buy: true,
    }
}
fn feeds(builder: &mut EnhancedCandlestickBuilder, start: u64, end: u64) {
    for venue in Venue::ALL {
        for market in [MarketKind::Perpetual, MarketKind::Spot] {
            builder.feeds.connected(venue, market, start);
            builder.feeds.heartbeat(venue, market, end);
        }
    }
}

#[test]
fn late_cross_feed_trade_updates_previous_minute_and_replays_do_not_add() {
    let mut builder = EnhancedCandlestickBuilder::new(60);
    assert!(builder.ingest(&trade(Venue::Binance, START, "1", 100.0), START));
    builder.drain_updates(START);
    assert!(builder.ingest(
        &trade(Venue::Binance, START + 60_010, "2", 200.0),
        START + 60_010
    ));
    let late = trade(Venue::Bybit, START + 59_990, "same", 1_000.0);
    assert!(builder.ingest(&late, START + 60_020));
    assert!(!builder.ingest(&late, START + 60_030));
    let rows = builder.drain_updates(START + 60_040);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].trade_delta.unwrap().perp, 1_100.0);
    assert_eq!(rows[0].trade_delta.unwrap().trade_count, Some(2));
    assert_eq!(rows[0].candle.close, 100.0);
    assert_eq!(rows[1].trade_delta.unwrap().perp, 200.0);
    assert!(builder.drain_updates(START + 60_050).is_empty());
}

#[test]
fn event_time_ohlc_is_identical_under_reordered_delivery() {
    let trades = [
        trade(Venue::Binance, START + 10, "1", 100.0),
        trade(Venue::Binance, START + 20, "2", 90.0),
        trade(Venue::Binance, START + 20, "3", 120.0),
    ];
    let replay = |order: [usize; 3]| {
        let mut builder = EnhancedCandlestickBuilder::new(60);
        for i in order {
            assert!(builder.ingest(&trades[i], START + 30));
        }
        builder.drain_updates(START + 40).remove(0)
    };
    let ordered = replay([0, 1, 2]);
    let shuffled = replay([2, 0, 1]);
    assert_eq!(ordered.candle, shuffled.candle);
    assert_eq!(ordered.trade_delta, shuffled.trade_delta);
    assert_eq!(ordered.candle.open, 100.0);
    assert_eq!(ordered.candle.close, 120.0);
}

#[test]
fn completeness_requires_all_feeds_the_entire_minute_and_finalization_delay() {
    let mut builder = EnhancedCandlestickBuilder::new(60);
    feeds(&mut builder, START, START + 60_000);
    builder.ingest(&trade(Venue::Binance, START, "1", 100.0), START);
    let forming = builder
        .drain_updates(START + 60_000)
        .remove(0)
        .trade_delta
        .unwrap();
    assert_eq!(forming.coverage_mask, Venue::TRADE_MASK);
    assert!(!forming.complete);
    assert!(!forming.finalized);
    let final_delta = builder
        .drain_updates(START + 60_000 + LATENESS_MS)
        .remove(0)
        .trade_delta
        .unwrap();
    assert!(final_delta.complete && final_delta.finalized);

    let mut one = EnhancedCandlestickBuilder::new(60);
    one.feeds
        .connected(Venue::Binance, MarketKind::Perpetual, START);
    one.feeds
        .heartbeat(Venue::Binance, MarketKind::Perpetual, START + 60_000);
    one.ingest(&trade(Venue::Binance, START, "1", 100.0), START);
    assert!(
        !one.drain_updates(START + 180_000)[0]
            .trade_delta
            .unwrap()
            .complete
    );

    let mut partial = EnhancedCandlestickBuilder::new(60);
    feeds(&mut partial, START + 1, START + 60_000);
    partial.ingest(&trade(Venue::Binance, START + 1, "1", 100.0), START + 1);
    assert_eq!(
        partial.drain_updates(START + 180_000)[0]
            .trade_delta
            .unwrap()
            .coverage_mask,
        0
    );
}

#[test]
fn reconnects_sequence_holes_conflicts_and_excess_lateness_invalidate_coverage() {
    for scenario in 0..4 {
        let mut builder = EnhancedCandlestickBuilder::new(60);
        feeds(&mut builder, START, START + 60_000);
        let original = trade(Venue::Binance, START, "1", 100.0);
        builder.ingest(&original, START);
        match scenario {
            0 => builder
                .feeds
                .disconnected(Venue::Bybit, MarketKind::Spot, START + 70_000),
            1 => {
                builder.ingest(&trade(Venue::Binance, START + 10, "3", 100.0), START + 10);
            }
            2 => {
                assert!(!builder.ingest(&trade(Venue::Binance, START, "1", 200.0), START));
            }
            _ => {
                assert!(!builder.ingest(
                    &trade(Venue::Bybit, START, "late", 100.0),
                    START + LATENESS_MS + 1
                ));
            }
        }
        assert!(
            !builder.drain_updates(START + 180_000)[0]
                .trade_delta
                .unwrap()
                .complete,
            "scenario {scenario}"
        );
        assert!(builder
            .feeds
            .take_invalidated()
            .contains_key(&(START / 1_000)));
    }
}

#[test]
fn identities_are_scoped_by_feed_and_missing_ids_are_never_counted() {
    let mut builder = EnhancedCandlestickBuilder::new(60);
    assert!(!builder.ingest(&trade(Venue::Coinbase, START, "retired", 100.0), START));
    for venue in Venue::PERP_VENUES {
        assert!(builder.ingest(&trade(venue, START, "1", 100.0), START));
    }
    let mut invalid = trade(Venue::Bybit, START, "2", 100.0);
    invalid.id = None;
    assert!(!builder.ingest(&invalid, START));
    let delta = builder.drain_updates(START)[0].trade_delta.unwrap();
    assert_eq!(delta.trade_count, Some(5));
    assert_eq!(delta.perp, 500.0);
}

#[test]
fn band_minutes_keep_venue_extremes_quote_volume_and_event_time_close() {
    let mut builder = EnhancedCandlestickBuilder::new(60);
    feeds(&mut builder, START, START + 60_000);
    let now = START + 1000;
    for t in [
        trade(Venue::Binance, START, "1", 99.0),
        trade(Venue::Kraken, START + 10, "30", 102.0),
        trade(Venue::Kraken, START + 2, "20", 105.0),
        trade(Venue::Kraken, START + 3, "21", 95.0),
    ] {
        assert!(builder.ingest(&t, now));
    }
    let mut spot = trade(Venue::Kraken, START + 15, "31", 500.0);
    spot.market = MarketKind::Spot;
    assert!(builder.ingest(&spot, now));
    let row = builder
        .drain_updates(START + 60_000 + LATENESS_MS)
        .remove(0);
    assert_eq!(row.candle.close, 99.0);
    let m = row.perp_bands.unwrap();
    assert_eq!(m.certified, Venue::PERP_MASK);
    assert_eq!(m.venues[Venue::Coinbase as usize], None);
    let k = m.venues[Venue::Kraken as usize].unwrap();
    assert_eq!(
        (k.high, k.low, k.close, k.volume),
        (105.0, 95.0, 102.0, 302.0)
    );
}
