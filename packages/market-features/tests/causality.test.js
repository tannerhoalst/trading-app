import test from 'node:test';
import assert from 'node:assert/strict';
import { FeatureEngine, decisionFromSnapshot, buildFeatureBars, storedRowToBar, replayDecision, decisionVector } from '../index.js';
import { chartFeatures } from '../chart.js';
const row = (minute, close = 100) => ({ candle_open_time: minute * 60, current_time: minute * 60000 + 59000,
  candle: { open: close, high: close, low: close, close, volume: 1 }, open_interest: 0,
  cumulative_perp_volume_delta: 0, cumulative_spot_volume_delta: 0,
  trade_delta: { universe_mask: 3839, perp: 10, spot: 5, perp_volume: 20, spot_volume: 15, complete: true, trade_count: 2 },
  derivatives: { funding_rate: 0.001, funding_venues: 15 } });
const commit = (record) => ({...record, sequence:record.sequence+1, previous_hash:record.checksum, checksum:record.checksum+'-commit', event:{kind:'commit', through_sequence:record.sequence, through_hash:record.checksum, durable_at_ms:record.durable_at_ms}});
const snapshot = () => ({ schema_version: 2, feature_schema_version: 2, symbol: 'BTCUSDT',
  as_of_ms: 180_000, available_through_ms: 180_000, through_sequence: 1, journal_hash: 'one', rows: [row(1), row(2)] });
test('a later correction cannot mutate an earlier decision or its source dataset', () => {
  const pinned = snapshot();
  const engine = new FeatureEngine(pinned);
  const before = engine.decision(180_000, '1m');
  const bytes = JSON.stringify(before);
  const update = { schema_version: 2, symbol: 'BTCUSDT', sequence: 2, previous_hash: 'one', checksum: 'two',
    durable_at_ms: 240_000, event: { kind: 'minutes', rows: [row(1, 500), row(3, 999)] } };
  engine.apply(update);
  assert.throws(()=>engine.decision(),/await commit/);
  engine.apply(commit(update));
  assert.equal(JSON.stringify(before), bytes);
  assert.deepEqual(decisionFromSnapshot(pinned, '1m'), before);
  assert.equal(engine.decision(240_000, '1m').bars[0].close, 500);
  assert.throws(() => engine.decision(180_000), /Earlier decisions/);
});
test('future exchange-time rows and unclosed bars cannot enter a decision', () => {
  const data = snapshot();
  const original = decisionFromSnapshot(data, '1m');
  data.rows.push(row(3, 1e9), row(100, 1e12));
  assert.deepEqual(decisionFromSnapshot(data, '1m'), original);
});
test('journal gaps, wrong identities, wrong schemas, and clock rollback fail closed', () => {
  const engine = new FeatureEngine(snapshot());
  const valid = { schema_version: 2, symbol: 'BTCUSDT', sequence: 2, previous_hash: 'one', checksum: 'two', durable_at_ms: 240_000, event: { kind: 'minutes', rows: [] } };
  for (const patch of [{sequence: 3}, {symbol: 'ENAUSDT'}, {previous_hash: 'wrong'}, {schema_version: 99}, {durable_at_ms: 1}])
    assert.throws(() => engine.apply({...valid, ...patch}));
  assert.equal(engine.sequence, 1);
});
test('chart rendering and headless replay use identical rolling features', () => {
  const rows = Array.from({length: 1600}, (_, i) => row(i + 1, 100 + i % 17));
  const minutes = rows.map(storedRowToBar);
  const shared = buildFeatureBars(minutes, '1m', 1601 * 60000).bars;
  const data = {...snapshot(), as_of_ms: 1601 * 60000, rows};
  assert.deepEqual(decisionFromSnapshot(data, '1m').bars, shared);
  assert.deepEqual(chartFeatures(data,'1m').bars,shared);
  assert.deepEqual(chartFeatures(data,'1m').decision,decisionVector(decisionFromSnapshot(data,'1m')));
});

test('appending arbitrary future events leaves a historical decision replay byte-identical', () => {
  const first = {schema_version:2, symbol:'BTCUSDT', sequence:1, previous_hash:'', checksum:'one', durable_at_ms:180000, event:{kind:'minutes',rows:[row(1),row(2)]}};
  const corrected = {schema_version:2, symbol:'BTCUSDT', sequence:3, previous_hash:'one-commit', checksum:'two', durable_at_ms:240000, event:{kind:'minutes',rows:[row(1,900),row(3,800)]}};
  const before = replayDecision([first, commit(first)], 'BTCUSDT', 180000, '1m');
  assert.deepEqual(replayDecision([first, commit(first), corrected, commit(corrected)], 'BTCUSDT', 180000, '1m'), before);
  const changed = replayDecision([first, commit(first), corrected, commit(corrected)], 'BTCUSDT', 240000, '1m');
  assert.notDeepEqual(changed, before);
  const vector = decisionVector(before);
  assert.equal(vector.features.close, 100);
  assert.ok(!('bars' in vector));
});

test('compact replay matches the full snapshot across repeated revisions, closure and expiry', () => {
  const engine = new FeatureEngine(snapshot());
  function compare(at, frame) {
    assert.deepEqual(engine.compactDecision(at, frame), decisionVector(engine.decision(at, frame)));
  }
  compare(180000, '1m');
  const before = engine.compactDecision(180000, '1m');
  const revision = {schema_version:2, symbol:'BTCUSDT', sequence:2, previous_hash:'one',
    checksum:'two', durable_at_ms:240000, event:{kind:'minutes', rows:[row(2,77),row(2,120),row(3,130),row(4,140)]}};
  engine.apply(revision);
  assert.throws(() => engine.compactDecision(240000), /boundary/);
  engine.apply(commit(revision));
  assert.equal(before.features.close, 100);
  for(const frame of ['1m','5m','15m']) {
    for(const at of [240000, 300000, 900000]) compare(at,frame);
  }
  compare(30 * 86400000, '5m');
});
