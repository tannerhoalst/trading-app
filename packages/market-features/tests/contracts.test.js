import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregateCandles } from '../timeframes.js';
import { FeatureEngine, decisionFromSnapshot, bindDecision } from '../index.js';
import { chartFeatures } from '../chart.js';
import { WINDOW_POLICY, REQUIRED_FEEDS } from '../contract.js';
import { eligibility } from '../eligibility.js';
import { encodeChartBar, decodeChartBar } from '../wire.js';
const minute = i => ({time:i*60000,open:100,high:100,low:100,close:100,volume:1,perpDelta:10,spotDelta:5,perpVolume:20,spotVolume:10,deltaComplete:true,deltaFinalized:true,tradeCoverageMask:3839});
const row = i => ({candle_open_time:i*60,candle:{open:100,high:100,low:100,close:100,volume:1},trade_delta:{universe_mask: 3839,perp:10,spot:5,perp_volume:20,spot_volume:10,complete:true,finalized:true,coverage_mask:3839}});
const snapshot = (rows, at) => ({schema_version:2,feature_schema_version:2,symbol:'BTCUSDT',as_of_ms:at,available_through_ms:at,through_sequence:0,journal_hash:'',rows});
test('time closure detects trailing, leading, interior and duplicate minute observations',()=>{
    for(const ids of [[0,1,2,3],[1,2,3,4],[0,1,3,4]]) {
        const bar=aggregateCandles(ids.map(minute),'5m',300000)[0];
        assert.equal(bar.deltaComplete,false); assert.equal(bar.bandInputPartial,true);
        assert.equal(bar.coverage.priceComplete,false); assert.equal(bar.coverage.observedMinutes,4);
    }
    assert.equal(aggregateCandles([0,1,2,3,4].map(minute),'5m',300000)[0].deltaComplete,true);
    assert.equal(aggregateCandles([0,1,2,3].map(minute),'5m',240000)[0].closed,false);
    assert.throws(()=>aggregateCandles([0,1,1,3,4].map(minute),'5m',300000),/unique/);
});
test('live, replay and oversized constructor inputs enforce identical versioned windows',()=>{
    const data=snapshot(Array.from({length:44640},(_,i)=>row(i)),44639*60000+30000);
    const engine=new FeatureEngine(data);
    assert.equal(engine.rows.size,WINDOW_POLICY.minutes);
    const replay=engine.decision(data.as_of_ms,'5m');
    const live=chartFeatures({...data,rows:data.rows.slice(-WINDOW_POLICY.minutes)},'5m');
    assert.deepEqual(live.decision.features,replay.bars.at(-1));
    assert.deepEqual(decisionFromSnapshot(data,'5m'),replay);
    assert.throws(()=>new FeatureEngine(data,{maxMinutes:44640}),/versioned window/);
    assert.throws(()=>decisionFromSnapshot({...data,window_policy:{...WINDOW_POLICY,id:'other'}}),/policy/);
});
test('stale data stays ineligible when recomputed now; no feed or coverage assumption is optimistic',()=>{
    const cutoff=1000000000;
    const bars=Array.from({length:1440},(_,i)=>({time:cutoff-(1440-i)*60000,coverage:{priceComplete:true,openInterestComplete:true,fundingComplete:true},deltaComplete:true,deltaFinalized:true,tradeCoverageMask:3839,rollingBands:{sampleCount:1440,partial:false},rollingCvd:{sampleCount:1440,partial:false}}));
    const feeds=REQUIRED_FEEDS.map(key=>({key,received_at_ms:cutoff,connected:true}));
    const input={bars,timeframe:'1m',cutoffMs:cutoff,latestMinuteMs:cutoff-60000,feeds};
    assert.equal(eligibility(input).eligible_for_decision,true);
    for(const changed of [{latestMinuteMs:cutoff-86400000},{feeds:feeds.slice(1)},{feeds:feeds.map(f=>({...f,received_at_ms:cutoff-120001}))},{bars:bars.filter((_,i)=>i!==100)},{bars:[{...bars.at(-1),deltaFinalized:false}]},{bars:[{...bars.at(-1),coverage:{priceComplete:false}}]}]) assert.equal(eligibility({...input,...changed}).eligible_for_decision,false);
    const publication={input_cutoff_ms:cutoff,feature_ready_at_ms:cutoff+20,published_at_ms:cutoff+25,eligibility:eligibility(input)};
    assert.equal(bindDecision(publication,cutoff+30).decision_time_ms,cutoff+30);
    assert.throws(()=>bindDecision(publication,cutoff),/precedes/);
    assert.throws(()=>bindDecision(publication,cutoff+10026),/not eligible/);
    assert.throws(()=>bindDecision({...publication,published_at_ms:undefined},cutoff+30));
});
test('display projection preserves chart values and sharply bounds the full minute snapshot',()=>{
    const data=snapshot(Array.from({length:WINDOW_POLICY.minutes},(_,i)=>row(i)),(WINDOW_POLICY.minutes-1)*60000+30000);
    const frame=chartFeatures(data,'1m');
    const encoded=frame.bars.map(encodeChartBar);
    const decoded=decodeChartBar(encoded.at(-1));
    assert.deepEqual(decoded.rollingBands,frame.bars.at(-1).rollingBands);
    assert.equal(Object.hasOwn(decoded, "sequentialVwap"), false);
    assert.equal(decoded.rollingCvd.score,frame.bars.at(-1).rollingCvd.score);
    assert.ok(Buffer.byteLength(JSON.stringify({...frame,bars:encoded}))<8*1024*1024);
});

test('default replay cutoff stays at the snapshot boundary even when the last durable input is older',()=>{
    const data={...snapshot([row(1),row(2)],240000),available_through_ms:180000};
    assert.deepEqual(new FeatureEngine(data).decision(undefined,'1m'),decisionFromSnapshot(data,'1m'));
});
test('large certified batches coalesce repeated minute revisions without publishing an unfinished batch',()=>{
    const engine=new FeatureEngine(snapshot([],180000));
    for(let i=1;i<=1000;i++) engine.apply({schema_version:2,symbol:'BTCUSDT',sequence:i,previous_hash:i===1?'':String(i-1),checksum:String(i),durable_at_ms:180000,event:{kind:'minutes',rows:[{...row(1),candle:{open:i,high:i,low:i,close:i,volume:1}}]}});
    assert.equal(engine.pending.size,1);
    assert.throws(()=>engine.decision(),/commit marker/);
    engine.apply({schema_version:2,symbol:'BTCUSDT',sequence:1001,previous_hash:'1000',checksum:'commit',durable_at_ms:180000,event:{kind:'commit',through_sequence:1000,through_hash:'1000',durable_at_ms:180000}});
    assert.equal(engine.decision(undefined,'1m').bars[0].close,1000);
});

test('legacy trade and funding masks retain their partial coverage', async () => {
    const { tradeDeltaToBar } = await import('../rollingCvd.js');
    const oldDelta = { ...row(0).trade_delta, coverage_mask: 255 };
    const bar = tradeDeltaToBar(oldDelta, 0);
    assert.equal(bar.tradeCoverageMask, 255);
    assert.equal(bar.deltaComplete, false);
    const oldMinute = { ...minute(0), fundingRate: 0.0001, fundingVenues: 15 };
    assert.equal(aggregateCandles([oldMinute], '1m', 60000)[0].coverage.fundingComplete, false);
    const complete = { ...oldMinute, fundingVenues: 47 };
    assert.equal(aggregateCandles([complete], '1m', 60000)[0].coverage.fundingComplete, true);
});

test('collection acceptance tracks exactly the feature publisher feed universe', async () => {
    const {readFileSync} = await import('node:fs');
    const criteria = JSON.parse(readFileSync(new URL('../../../artifacts/acceptance/criteria.json', import.meta.url)));
    assert.deepEqual(criteria.required_feeds, REQUIRED_FEEDS);
});

test('price-only admission requires evidence for all five Binance minutes, independently of other feeds', () => {
    const rows = Array.from({length:5},(_,i)=>({...row(i),
        provenance:{candle:'live_stream',perp_cvd:'live_stream'},
        trade_delta:{...row(i).trade_delta,complete:false,coverage_mask:1}}));
    const data = {...snapshot(rows,300000),feed_health:[{key:'binance:perpetual',connected:true,received_at_ms:300000}]};
    const evidence=()=>decisionFromSnapshot(data,'5m').eligibility;
    assert.equal(evidence().eligible_for_decision,false);
    assert.equal(evidence().price_only.eligible_for_decision,true);
    rows[2].provenance.perp_cvd='historical_archive';
    assert.equal(evidence().price_only.eligible_for_decision,false);
    rows[2].provenance.candle='futures_kline';
    rows[2].candle_checked_at_ms=179999;
    assert.equal(evidence().price_only.eligible_for_decision,false);
    rows[2].candle_checked_at_ms=180000;
    assert.equal(evidence().price_only.eligible_for_decision,true);
    data.feed_health[0].connected=false;
    assert.equal(evidence().price_only.eligible_for_decision,false);
});
