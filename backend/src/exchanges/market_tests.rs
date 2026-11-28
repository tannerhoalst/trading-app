use super::*;
use crate::domain::{Instrument, MarketKind};
use serde_json::json;

#[test]
fn ethena_adapters_accept_only_the_selected_market_and_normalize_units() {
    let ena = Instrument::Ethena;
    let trades = json!({"topic":"publicTrade.ENAUSDT","data":[
        {"s":"ENAUSDT","p":"0.18735","v":"12","S":"Buy","T":1234},
        {"s":"BTCUSDT","p":"65000","v":"10","S":"Buy","T":1234}
    ]});
    for kind in [MarketKind::Spot, MarketKind::Perpetual] {
        let parsed = bybit::parse_bybit(ena, &trades, kind);
        assert_eq!(parsed.trades.len(), 1);
        assert_eq!(parsed.trades[0].quantity_base, 12.0);
        assert!(bybit::parse_bybit(Instrument::Bitcoin, &trades, kind)
            .trades
            .is_empty());
    }
    let trades = json!({"arg":{"channel":"trades","instId":"ENA-USDT-SWAP"},"data":[{"instId":"ENA-USDT-SWAP","px":"0.18735","sz":"5","side":"buy","ts":"1234"}]});
    assert_eq!(
        okx::parse_okx(ena, &trades, 10.0).trades[0].quantity_base,
        50.0
    );
    assert!(okx::parse_okx(Instrument::Bitcoin, &trades, 10.0)
        .trades
        .is_empty());
    let metadata = json!({"tokens":[{"name":"USDC","index":0},{"name":"HYENA","index":168},{"name":"UENA","index":338}],"universe":[{"name":"@127","tokens":[168,0]},{"name":"@206","tokens":[338,0]}]});
    assert_eq!(
        hyperliquid::hyperliquid_spot_coin(ena, &metadata).as_deref(),
        Some("@206")
    );
    assert!(hyperliquid::hyperliquid_spot_coin(Instrument::Bitcoin, &metadata).is_none());
    let trades = json!({"channel":"trades","data":[
        {"coin":"ENA","px":"0.18735","sz":"5","side":"B","time":1234},
        {"coin":"@206","px":"0.18735","sz":"7","side":"B","time":1234},
        {"coin":"BTC","px":"65000","sz":"999","side":"B","time":1234},
        {"coin":"HYENA","px":"0.1","sz":"999","side":"B","time":1234}
    ]});
    let parsed = hyperliquid::parse_hyperliquid(ena, &trades, "@206");
    assert_eq!(parsed.trades.len(), 2);
    assert_eq!(parsed.trades[0].market, MarketKind::Perpetual);
    assert_eq!(parsed.trades[1].market, MarketKind::Spot);
}

#[test]
fn ethena_funding_uses_ethena_symbols_and_intervals() {
    let ena = Instrument::Ethena;
    let rate = json!({"symbol":"ENAUSDT","lastFundingRate":"0.0001"});
    let info = json!([{"symbol":"BTCUSDT","fundingIntervalHours":8},{"symbol":"ENAUSDT","fundingIntervalHours":4}]);
    assert_eq!(
        binance::funding::parse_funding(ena, &rate, &info, 1234)
            .unwrap()
            .rate_8h,
        0.0002
    );
    assert!(binance::funding::parse_funding(Instrument::Bitcoin, &rate, &info, 1234).is_none());
    let rate = json!({"result":{"list":[{"symbol":"ENAUSDT","fundingRate":"0.0001","fundingIntervalHour":"4"}]}});
    assert_eq!(
        bybit::parse_funding(ena, &rate, &json!(null), 1234)
            .unwrap()
            .rate_8h,
        0.0002
    );
    let rate = json!([{"universe":[{"name":"BTC"},{"name":"ENA"}]},[{"funding":"1"},{"funding":"0.0001"}]]);
    assert_eq!(
        hyperliquid::parse_funding(ena, &rate, &json!(null), 1234)
            .unwrap()
            .rate_8h,
        0.0008
    );
}

#[test]
fn live_adapters_retain_identities_execution_counts_and_reject_unknown_sides() {
    let instrument = Instrument::Bitcoin;
    let bybit = json!({"topic":"publicTrade.BTCUSDT","data":[{"s":"BTCUSDT","p":"100","v":"2","S":"Buy","T":1790812800000u64,"i":"trade-1"}]});
    let parsed = bybit::parse_bybit(instrument, &bybit, MarketKind::Spot);
    assert_eq!(parsed.trades[0].id.as_deref(), Some("trade-1"));
    let mut bad = bybit.clone();
    bad["data"][0]["S"] = json!("unknown");
    let parsed = bybit::parse_bybit(instrument, &bad, MarketKind::Spot);
    assert!(parsed.trades.is_empty());
    assert_eq!(parsed.gaps.len(), 1);
    let okx = json!({"arg":{"channel":"trades","instId":"BTC-USDT-SWAP"},"data":[{"instId":"BTC-USDT-SWAP","px":"100","sz":"2","side":"buy","ts":"1790812800000","tradeId":"123","count":"4"}]});
    let parsed = okx::parse_okx(instrument, &okx, 0.01);
    assert_eq!(parsed.trades[0].id.as_deref(), Some("123"));
    assert_eq!(parsed.trades[0].count, 4);
    let hl = json!({"channel":"trades","data":[{"coin":"BTC","px":"100","sz":"2","side":"B","time":1790812800000u64,"tid":456}]});
    let parsed = hyperliquid::parse_hyperliquid(instrument, &hl, "@142");
    assert_eq!(parsed.trades[0].id.as_deref(), Some("1790812800000:456"));
}

#[test]
fn coinbase_and_kraken_report_signed_base_trades_and_relative_funding() {
    use super::{coinbase, kraken};
    use crate::domain::MarketKind;
    let market = Instrument::Ethena;
    let time = "2026-11-26T17:34:40.849054727Z";
    let mut trade = json!({"type":"match","product_id":"ENA-USD","side":"sell","trade_id":51,"time":time,"size":"2.5","price":".1"});
    let spot = coinbase::spot(market, &trade).trades.remove(0);
    assert!(spot.is_buy);
    assert_eq!(spot.quantity_base, 2.5);
    trade["type"] = "last_match".into();
    assert!(coinbase::spot(market, &trade).trades.is_empty());
    let contract = market.deribit_perp();
    let ticker = json!({"instrument_name":contract,"timestamp":1000,"state":"open","open_interest":125.5,"mark_price":0.1,"current_funding":-0.0001});
    let updates = coinbase::perp(
        market,
        &json!({"params":{"channel":format!("ticker.{contract}.100ms"),"data":ticker}}),
    );
    assert_eq!(updates.open_interest[0].1, 125.5);
    assert_eq!(
        coinbase::funding(market, &json!({"result":ticker}))
            .unwrap()
            .rate_8h,
        -0.0001
    );
    let row = json!({"instrument_name":contract,"timestamp":1000,"direction":"sell","price":0.1,"amount":500.0,"contracts":100,"trade_id":"USDC-9","trade_seq":10});
    let perp = coinbase::perp(
        market,
        &json!({"params":{"channel":format!("trades.{contract}.100ms"),"data":[row]}}),
    )
    .trades
    .remove(0);
    assert!(!perp.is_buy);
    assert_eq!(perp.quantity_base, 500.0);
    for (kind, symbol) in [
        (MarketKind::Spot, "ENA/USD"),
        (MarketKind::Perpetual, "PF_ENAUSD"),
    ] {
        let msg = json!({"channel":"trade","type":"update","data":[{"symbol":symbol,"qty":1.5,"price":0.1,"trade_id":123,"side":"buy","timestamp":time}]});
        let trade = kraken::trades(market, &msg, kind).trades.remove(0);
        assert_eq!(trade.market, kind);
        assert!(trade.is_buy);
        assert_eq!(trade.quantity_base, 1.5);
        assert!(kraken::trades(Instrument::Bitcoin, &msg, kind)
            .trades
            .is_empty());
    }
    let (updates, funding) = kraken::ticker(
        market,
        &json!({"result":"success","serverTime":time,"ticker":{"symbol":"PF_ENAUSD","markPrice":0.1,"openInterest":30,"fundingRatePrediction":1,"relativeFundingRatePrediction":0.01,"relativeFundingRate":-0.0001}}),
    );
    assert_eq!(updates.open_interest[0].1, 30.0);
    assert_eq!(funding.unwrap().rate_8h, -0.0008);
}
