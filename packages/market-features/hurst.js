// Linear DFA of 1,439 signed close-to-close log returns.
export const HURST_WINDOW = 1440;
const WINDOW = HURST_WINDOW;
const SCALES = [8, 16, 32, 64, 128];
const FIVE_MINUTES = 300_000;

// The integrated, demeaned return profile equals log close plus a linear
// function of time. A local linear detrend removes that function exactly.
function blockResidual(logPrices, start, size) {
	const origin = logPrices[start];
	const center = (size - 1) / 2;
	let sum = 0;
	let covariance = 0;
	for (let i = 0; i < size; i++) {
		const price = logPrices[start + i] - origin;
		sum += price;
		covariance += (i - center) * price;
	}
	const mean = sum / size;
	const slope = (12 * covariance) / (size * (size * size - 1));
	let squaredError = 0;
	for (let i = 0; i < size; i++) {
		const residual = logPrices[start + i] - origin - mean - slope * (i - center);
		squaredError += residual * residual;
	}
	return squaredError;
}

function windowExponent(errors, end) {
	let regression = 0;
	for (const [index, scale] of SCALES.entries()) {
		// Slide the block one return at a time, using every alignment inside the window.
		const blocks = WINDOW - scale;
		let sum = 0;
		for (let right = end - blocks + 1; right <= end; right++)
			sum += errors[index][right];
		if (sum === 0) return null;
		const logFluctuation = 0.5 * Math.log2(sum / (blocks * scale));
		// log2(scales) = [3,4,5,6,7], centered at 5 with sum of squares 10.
		regression += (index - 2) * logFluctuation;
	}
	return regression / 10;
}

export function rollingHurst(bars) {
	const values = Array(bars.length).fill(null);
	if (bars.length < WINDOW) return values;
	const logPrices = bars.map((bar) => Math.log(bar.close));
	// Adjacent rolling windows reuse the same detrended blocks. Cache each
	// block's error once per scale during this publication (including repairs).
	const errors = SCALES.map(() => new Float64Array(bars.length));
	let run = 0;
	for (let end = 0; end < bars.length; end++) {
		const bar = bars[end];
		if (!bar.closed || !bar.coverage.priceComplete || !Number.isFinite(logPrices[end])) {
			run = 0;
			continue;
		}
		run = end > 0 && bar.time === bars[end - 1].time + FIVE_MINUTES ? run + 1 : 1;
		for (const [index, scale] of SCALES.entries()) {
			if (run < scale) break;
			errors[index][end] = blockResidual(logPrices, end - scale + 1, scale);
		}
		if (run >= WINDOW) values[end] = windowExponent(errors, end);
	}
	return values;
}
