import assert from 'node:assert/strict';
import test from 'node:test';
import {
	FundingIndicator,
	fundingPercentRange
} from '../src/lib/trading-charts/indicators/FundingIndicator.js';

test('funding fits signed visible ranges and preserves percentage conversion', () => {
	assert.deepEqual(fundingPercentRange([5, 10]), { min: 0.05, max: 0.1 });
	assert.deepEqual(fundingPercentRange([-10, -5]), { min: -0.1, max: -0.05 });
	const indicator = new FundingIndicator();
	indicator.updateRange([-25, 100]);
	assert.equal(indicator.getCursorReadout(5, 100).text, '+1.0000%');
	assert.equal(indicator.getCursorReadout(95, 100).text, '-0.2500%');
	assert.equal(indicator.readBasisPoints({ fundingRate: 0.0001 }), 1);
	assert.equal(indicator.colorForValue(0.01), '#22c55e');
	assert.equal(indicator.colorForValue(-0.01), '#ef4444');
	const flat = fundingPercentRange([5, 5]);
	assert.ok(flat.min < 0.05 && flat.max > 0.05 && flat.min > 0);
});
