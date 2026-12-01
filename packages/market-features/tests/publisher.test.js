import test from 'node:test';
import assert from 'node:assert/strict';
import { chartFeatures } from '../chart.js';
import { buildFeatureBars, storedRowToBar, decisionFromSnapshot, decisionVector } from '../index.js';
import { PRICE_HISTORY_MINUTES, CHART_HISTORY_MINUTES, TIMEFRAMES } from '../contract.js';
const start=Date.UTC(2026,9,1);
const row=(i)=>({candle_open_time:start/1000+i*60,
    candle:{open:100+i%17,high:120,low:90,close:101+i%17,volume:1+i%11},
    perp_bands:{certified:63, venues:Array.from({length:6},()=>({high:120,low:90,close:101+i%17,volume:1+i%11}))},
    trade_delta:{universe_mask: 3839,perp:i%13-6,spot:2,complete:true,perp_volume:100,spot_volume:100,trade_count:100}});
const data=(rows)=>({schema_version:2,feature_schema_version:2,symbol:'BTCUSDT',through_sequence:1,journal_hash:'test',as_of_ms:start+rows.length*60000-30000,rows});

test('hidden warmup survives display clipping and corrections update dependent server features',()=>{
    const input=data(Array.from({length:PRICE_HISTORY_MINUTES},(_,i)=>row(i)));
    for(const timeframe of ['1m','5m']) {
        const frame=chartFeatures(input,timeframe);
        const full=buildFeatureBars(input.rows.map(storedRowToBar),timeframe,input.as_of_ms).bars.filter(b=>b.time>=frame.from_ms);
        assert.deepEqual(frame.bars,full);
        assert.ok(frame.bars.length<=CHART_HISTORY_MINUTES);
        assert.equal(frame.bars[0].rollingBands.sampleCount,1440);
        assert.equal(frame.bars[0].rollingCvd.sampleCount,1440);
        const copy=structuredClone(input);
        const index=Math.floor((frame.from_ms-start)/60000)-1;
        copy.rows[index].candle={open:1000,high:1000,low:1000,close:1000,volume:500};
        copy.rows[index].perp_bands.venues[3]={high:1000,low:1000,close:1000,volume:500};
        copy.rows[index].trade_delta.perp=50000;
        const changed=chartFeatures(copy,timeframe);
        if (timeframe === '5m') {
            assert.ok(Number.isFinite(frame.bars[0].hurstExponent));
            assert.notEqual(changed.bars[0].hurstExponent, frame.bars[0].hurstExponent);
            assert.equal(frame.decision.features.hurstExponent, frame.bars.at(-2).hurstExponent);
            assert.equal(frame.bars.at(-1).hurstExponent, null);
        } else assert.equal(frame.bars[0].hurstExponent, null);
        assert.notEqual(changed.bars[0].rollingBands.vwap,frame.bars[0].rollingBands.vwap);
        assert.notEqual(changed.bars[0].rollingCvd.score,frame.bars[0].rollingCvd.score);
        assert.deepEqual(chartFeatures(copy,timeframe),changed);
    }
});
test('each supported view publishes the same closed decision as immutable replay',()=>{
    const input=data(Array.from({length:1500},(_,i)=>row(i)));
    for(const timeframe of Object.keys(TIMEFRAMES)) {
        const frame=chartFeatures(input,timeframe);
        assert.deepEqual(frame.decision,decisionVector(decisionFromSnapshot(input,timeframe)));
        const last=frame.decision.features;
        if(last) assert.ok(last.time+TIMEFRAMES[timeframe]*1000<=input.as_of_ms);
        assert.ok(frame.bars.every(b=>!Object.hasOwn(b,'sequentialVwap')));
        assert.ok(!Object.hasOwn(frame,'sequential_vwap') && !Object.hasOwn(frame.decision,'sequential_vwap'));
    }
});
test('a forming bar is visible while the decision remains closed and a correction cannot mutate a published frame',()=>{
    const input=data(Array.from({length:10},(_,i)=>row(i)));
    const before=chartFeatures(input,'5m'); const bytes=JSON.stringify(before);
    assert.equal(before.bars.length,2);
    assert.equal(before.decision.features.time,start);
    input.rows[9].candle={open:900,high:900,low:900,close:900,volume:100};
    const after=chartFeatures(input,'5m');
    assert.notEqual(before.bars[1].close,after.bars[1].close);
    assert.deepEqual(before.decision,after.decision);
    assert.equal(JSON.stringify(before),bytes);
});
test('empty and sparse inputs produce explicit partial coverage instead of invented observations',()=>{
    const empty=chartFeatures({...data([]),as_of_ms:start},'5m');
    assert.deepEqual(empty.bars,[]); assert.equal(empty.decision.features,null);
    const frame=chartFeatures({...data([row(0),row(4),row(5)]),as_of_ms:start+300000},'5m');
    assert.equal(frame.bars[0].deltaComplete,false);
    assert.equal(frame.bars[0].rollingBands.partial,true);
});

test('OI background scores verified close levels over 1440 selected candles and replays corrections', () => {
    const rows = Array.from({length: 1442 * 5}, (_, i) => {
        const level = i < 5 ? 500 : 100;
        return {...row(i), open_interest: level, open_interest_ohlc: {
            venue_mask: 47,
            open: level - 1, high: level, low: level - 1, close: level, coverage_complete: true
        }};
    });
    rows[9].open_interest_ohlc.coverage_complete = false;
    const input = data(rows);
    const before = chartFeatures(input, '5m');
    assert.equal(before.bars[0].openInterestZScore, 0);
    assert.equal(before.bars[1].openInterestZScore, null);
    assert.ok(before.bars[1439].openInterestZScore < 0);
    assert.equal(before.bars[1440].openInterestZScore, 0);
    for (const r of rows.slice(1440 * 5, 1441 * 5)) {
        r.open_interest = 105;
        r.open_interest_ohlc = {venue_mask: 47,open: 110, high: 110, low: 105, close: 105, coverage_complete: true};
    }
    const after = chartFeatures(input, '5m');
    // Falling OI within this candle, but an above-average closing level.
    const score = after.bars[1440].openInterestZScore;
    assert.ok(Math.abs(score - Math.sqrt(1438)) < 1e-9);
    assert.equal(after.decision.features.openInterestZScore, score);
    assert.deepEqual(after.bars[1439], before.bars[1439]);
    assert.deepEqual(after.bars[1440].rollingCvd, before.bars[1440].rollingCvd);
});

test('perp HLC is rolled per venue before weighting, with shared volume weights for mean and variance', () => {
    const rows = Array.from({ length: 10 }, (_, i) => ({
        ...row(i), perp_bands: { certified: 63, venues: Array(6).fill(null) }
    }));
    const sample = (high, low, close, volume) => ({high, low, close, volume});
    rows[0].perp_bands.venues[0] = sample(140, 100, 130, 1);
    rows[0].perp_bands.venues[5] = sample(115, 90, 95, 4);
    rows[1].perp_bands.venues[0] = sample(105, 80, 100, 3);
    rows[3].perp_bands.venues[5] = sample(130, 100, 120, 2);
    for (let venue = 0; venue < 6; venue++) rows[5].perp_bands.venues[venue] = sample(200, 200, 200, 1);
    const snapshot = {...data(rows), as_of_ms: start + 10 * 60_000};
    const [first, second] = chartFeatures(snapshot, '5m').bars;
    assert.deepEqual(first.bandInput, sample(134, 86, 112, 10));
    const typical = (134 + 86 + 112) / 3;
    const mean = (10 * typical + 5 * 200) / 15;
    const std = Math.sqrt((10 * (typical - mean) ** 2 + 5 * (200 - mean) ** 2) / 15);
    assert.ok(Math.abs(second.rollingBands.vwap - mean) < 1e-12);
    assert.ok(Math.abs(second.rollingBands.bandStd - std) < 1e-12);
    assert.ok(Math.abs(second.rollingBands.upperBand - (mean + 2.5 * std)) < 1e-12);
    assert.equal(first.high, 120); // The traded Binance chart price has its own history.
    rows[2].perp_bands.certified &= ~(1 << 3);
    const corrected = chartFeatures(snapshot, '5m').bars;
    assert.equal(corrected[0].rollingBands.vwap, null);
    assert.equal(corrected[1].rollingBands.sampleCount, 1);
    assert.equal(corrected[1].rollingBands.partial, true);
    assert.equal(corrected[1].rollingBands.vwap, 200);
    rows[2].perp_bands.venues[3] = sample(111, 111, 111, 1);
    assert.equal(chartFeatures(snapshot, '5m').bars[0].rollingBands.vwap, null);
    const forming = chartFeatures({...snapshot, as_of_ms: start + 2.5 * 60_000}, '5m').bars[0];
    assert.ok(Number.isFinite(forming.rollingBands.vwap) && forming.rollingBands.partial);
    for (const r of rows) delete r.perp_bands;
    assert.ok(chartFeatures(snapshot, '5m').bars.every(b => b.rollingBands.vwap === null));
});
