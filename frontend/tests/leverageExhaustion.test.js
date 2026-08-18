import test from 'node:test';
import assert from 'node:assert/strict';
import { calculateLeverageExhaustion } from '../src/lib/utils/leverageExhaustion.js';

const OPTIONS = {
	lookbackMs: 15 * 60_000,
	baselineMs: 24 * 60 * 60_000,
	minimumSamples: 2,
	priceFloor: 0,
	priceFull: 0.001,
	oiFloor: 0,
	oiFull: 0.0005
};

function barsForMove({ finalClose, finalOi, liquidationSide = null }) {
	const closes = [100, 100.01, 100.02, 100.03, 100.04, 100.05, finalClose];
	const oi = [1000, 1000, 1000, 1000, 1000, 1000, finalOi];
	return closes.map((close, index) => ({
		time: index * 5 * 60_000,
		open: close,
		high: close,
		low: close,
		close,
		volume: 1_000_000,
		openInterest: oi[index],
		buyLiquidations:
			liquidationSide === null
				? null
				: liquidationSide === 'buy' && index === closes.length - 1
					? 100_000
					: 0,
		sellLiquidations:
			liquidationSide === null
				? null
				: liquidationSide === 'sell' && index === closes.length - 1
					? 100_000
					: 0
	}));
}

test('falling price with contracting OI produces blue leverage exhaustion', () => {
	const results = calculateLeverageExhaustion(
		barsForMove({ finalClose: 99.5, finalOi: 995 }),
		OPTIONS
	);
	const latest = results.at(-1);
	assert.ok(latest.score < 0);
	assert.ok(latest.oiChange < 0);
	assert.equal(latest.liquidationConfirmed, false);
});

test('rising price with contracting OI produces red leverage exhaustion', () => {
	const results = calculateLeverageExhaustion(
		barsForMove({ finalClose: 100.6, finalOi: 995 }),
		OPTIONS
	);
	assert.ok(results.at(-1).score > 0);
});

test('direction-matched forced liquidation raises confidence without changing direction', () => {
	const unconfirmed = calculateLeverageExhaustion(
		barsForMove({ finalClose: 99.5, finalOi: 995 }),
		OPTIONS
	).at(-1);
	const confirmed = calculateLeverageExhaustion(
		barsForMove({ finalClose: 99.5, finalOi: 995, liquidationSide: 'sell' }),
		OPTIONS
	).at(-1);

	assert.ok(confirmed.score < 0);
	assert.ok(Math.abs(confirmed.score) > Math.abs(unconfirmed.score));
	assert.equal(confirmed.liquidationConfirmed, true);
});

test('the first locally observed forced order can confirm without cumulative history', () => {
	const bars = barsForMove({ finalClose: 99.5, finalOi: 995 });
	bars.at(-1).sellLiquidationEvent = 100_000;
	const latest = calculateLeverageExhaustion(bars, OPTIONS).at(-1);

	assert.ok(latest.score < 0);
	assert.equal(latest.liquidationConfirmed, true);
});

test('expanding OI remains neutral even during a large price move', () => {
	const results = calculateLeverageExhaustion(
		barsForMove({ finalClose: 99.5, finalOi: 1005, liquidationSide: 'sell' }),
		OPTIONS
	);
	assert.equal(results.at(-1), null);
});
