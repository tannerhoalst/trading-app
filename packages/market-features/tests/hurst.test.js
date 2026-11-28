import test from "node:test";
import assert from "node:assert/strict";
import { rollingHurst } from "../hurst.js";

function history(count) {
	let seed = 12;
	let logPrice = 5;
	return Array.from({ length: count }, (_, i) => {
		seed = (1664525 * seed + 1013904223) >>> 0;
		logPrice += (seed / 2 ** 32 - 0.5) * 0.002;
		return { time: i * 300_000, close: Math.exp(logPrice), closed: true, coverage: { priceComplete: true } };
	});
}

test("rolling estimate matches independent DFA on integrated, demeaned log returns", () => {
	const bars = history(1442);
	const values = rollingHurst(bars);
	assert.ok(values.slice(0, 1439).every((v) => v === null));
	// Python statistics.linear_regression on every overlapping block and on log RMS vs log scale.
	const expected = [0.4975860244003999, 0.49761999175333577, 0.4975577592331661];
	expected.forEach((value, i) => assert.ok(Math.abs(values[1439 + i] - value) < 1e-10));
	bars.at(-1).closed = false;
	assert.deepEqual(rollingHurst(bars), [...values.slice(0, -1), null]);
	assert.equal(rollingHurst(bars.map((bar) => ({ ...bar, close: 100 }))).at(-2), null);
});

test("a missing or incomplete candle requires 1,440 consecutive closes after the gap", () => {
	const bars = history(2881);
	bars[1440].coverage.priceComplete = false;
	for (const input of [bars, bars.filter((_, i) => i !== 1440)]) {
		const values = rollingHurst(input);
		assert.ok(Number.isFinite(values[1439]));
		assert.ok(values.slice(1440, -1).every((v) => v === null));
		assert.ok(Number.isFinite(values.at(-1)));
	}
});
