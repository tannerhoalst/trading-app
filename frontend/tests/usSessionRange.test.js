import assert from 'node:assert/strict';
import test from 'node:test';

import { UsSessionRangeRenderer } from '../src/lib/chart/renderers/UsSessionRangeRenderer.js';
import {
	calculateUsSessionRanges,
	getUsSessionKey
} from '../../packages/market-features/usSessionRange.js';

test('uses the open-interest cyan hue for the session range box', () => {
	const renderer = new UsSessionRangeRenderer();
	assert.equal(renderer.fillColor, 'rgba(56, 189, 248, 0.045)');
	assert.equal(renderer.lineColor, 'rgba(56, 189, 248, 0.55)');
});

test('uses America/New_York cash hours on both sides of daylight-saving time', () => {
	assert.equal(getUsSessionKey(Date.UTC(2026, 2, 6, 14, 30)), '2026-03-06');
	assert.equal(getUsSessionKey(Date.UTC(2026, 2, 9, 13, 30)), '2026-03-09');
	assert.equal(getUsSessionKey(Date.UTC(2026, 2, 9, 19, 59)), '2026-03-09');
	assert.equal(getUsSessionKey(Date.UTC(2026, 2, 9, 20, 0)), null);
});

test('excludes weekends and premarket candles', () => {
	assert.equal(getUsSessionKey(Date.UTC(2026, 2, 7, 15, 0)), null);
	assert.equal(getUsSessionKey(Date.UTC(2026, 2, 9, 13, 29)), null);
});

test('uses only in-session candles to calculate the observed rectangle', () => {
	const bars = [
		{ time: Date.UTC(2026, 2, 9, 13, 25), open: 100, high: 120, low: 80, close: 100, volume: 1 },
		{ time: Date.UTC(2026, 2, 9, 13, 30), open: 100, high: 101, low: 99, close: 100, volume: 1 },
		{ time: Date.UTC(2026, 2, 9, 16, 0), open: 100, high: 105, low: 98, close: 104, volume: 2 },
		{ time: Date.UTC(2026, 2, 9, 19, 55), open: 104, high: 104, low: 97, close: 103, volume: 3 },
		{ time: Date.UTC(2026, 2, 9, 20, 0), open: 103, high: 130, low: 70, close: 100, volume: 1 }
	];

	assert.deepEqual(calculateUsSessionRanges(bars), [
		{
			sessionKey: '2026-03-09',
			firstIndex: 1,
			lastIndex: 3,
			high: 105,
			low: 97
		}
	]);
});

test('does not build ranges from continuity placeholders', () => {
	const timestamp = Date.UTC(2026, 2, 9, 13, 30);
	assert.deepEqual(
		calculateUsSessionRanges([
			{ time: timestamp, open: 100, high: 100, low: 100, close: 100, volume: 0 }
		]),
		[]
	);
});
