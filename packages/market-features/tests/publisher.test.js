import test from 'node:test';
import assert from 'node:assert/strict';
import { chartFeatures } from '../chart.js';
import { buildFeatureBars, storedRowToBar, decisionFromSnapshot, decisionVector } from '../index.js';
import { PRICE_HISTORY_MINUTES, CHART_HISTORY_MINUTES, TIMEFRAMES } from '../contract.js';
const start=Date.UTC(2026,9,1);
const row=(i)=>({candle_open_time:start/1000+i*60,
    candle:{open:100+i%17,high:120,low:90,close:101+i%17,volume:1+i%11},
    trade_delta:{perp:i%13-6,spot:2,complete:true,perp_volume:100,spot_volume:100,trade_count:100}});
const data=(rows)=>({schema_version:2,feature_schema_version:2,symbol:'BTCUSDT',through_sequence:1,journal_hash:'test',as_of_ms:start+rows.length*60000-30000,rows});

test('hidden warmup survives display clipping and corrections update dependent server features',()=>{
    const input=data(Array.from({length:PRICE_HISTORY_MINUTES},(_,i)=>row(i)));
    for(const timeframe of ['1m','5m']) {
        const frame=chartFeatures(input,timeframe);
        const full=buildFeatureBars(input.rows.map(storedRowToBar),timeframe,input.as_of_ms).bars.filter(b=>b.time>=frame.from_ms);
        assert.deepEqual(frame.bars.map(({sequentialVwap,...bar})=>bar),full);
        assert.ok(frame.bars.length<=CHART_HISTORY_MINUTES);
        assert.equal(frame.bars[0].rollingBands.sampleCount,1440);
        assert.equal(frame.bars[0].rollingCvd.sampleCount,1440);
        const copy=structuredClone(input);
        const index=Math.floor((frame.from_ms-start)/60000)-1;
        copy.rows[index].candle={open:1000,high:1000,low:1000,close:1000,volume:500};
        copy.rows[index].trade_delta.perp=50000;
        const changed=chartFeatures(copy,timeframe);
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
        assert.ok(frame.bars.every(b=>Object.hasOwn(b,'sequentialVwap')));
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
