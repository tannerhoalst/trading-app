/** Population statistics for the last N candle slots. Null occupies a slot without contributing a sample. */
export function rollingDistribution(windowBars, revisable = false) {
	if (!Number.isInteger(windowBars) || windowBars < 2)
		throw new Error("Lookback must be an integer of at least two candles");
	const raw = [];
	const minimum = [];
	const maximum = [];
	let minHead = 0;
	let maxHead = 0;
	let sampleCount = 0;
	let mean = 0;
	let m2 = 0;
	// A correction resumes the exact floating-point moments of the preceding slot.
	const moments = [];
	let next = 0;
	function addExtrema(index, value) {
		while (minimum.length > minHead && raw[minimum.at(-1)] >= value) minimum.pop();
		while (maximum.length > maxHead && raw[maximum.at(-1)] <= value) maximum.pop();
		minimum.push(index);
		maximum.push(index);
	}
	return function observe(value, index = next) {
		if (index !== next) {
			({ mean, m2, sampleCount } = index ? moments[index - 1] : { mean: 0, m2: 0, sampleCount: 0 });
			minimum.length = 0;
			maximum.length = 0;
			minHead = 0;
			maxHead = 0;
			for (let j = Math.max(0, index - windowBars + 1); j < index; j++)
				if (raw[j] !== null) addExtrema(j, raw[j]);
		}
		next = index + 1;
		raw[index] = value;
		const cutoff = index - windowBars;
		let rebuildMoments = index % windowBars === 0;
		if (cutoff >= 0 && raw[cutoff] !== null) {
			const oldM2 = m2;
			const distance = raw[cutoff] - mean;
			sampleCount--;
			if (sampleCount) {
				mean -= distance / sampleCount;
				m2 -= distance * (raw[cutoff] - mean);
				// Rebase after an extreme expires rather than keeping cancellation noise.
				rebuildMoments ||= oldM2 > 0 && m2 <= oldM2 * 1e-10;
			} else {
				mean = 0;
				m2 = 0;
			}
		}
		if (value !== null) {
			sampleCount++;
			const distance = value - mean;
			mean += distance / sampleCount;
			m2 += distance * (value - mean);
		}
		if (rebuildMoments) {
			mean = 0;
			m2 = 0;
			let count = 0;
			for (let j = Math.max(0, cutoff + 1); j <= index; j++) {
				if (raw[j] === null) continue;
				const distance = raw[j] - mean;
				mean += distance / ++count;
				m2 += distance * (raw[j] - mean);
			}
		}
		// Expire observations outside the trailing window.
		while (minHead < minimum.length && minimum[minHead] <= cutoff) minHead++;
		while (maxHead < maximum.length && maximum[maxHead] <= cutoff) maxHead++;
		// Exclude the current candle when testing a fresh breakout of this same window.
		const previousMin = minHead < minimum.length ? raw[minimum[minHead]] : null;
		const previousMax = maxHead < maximum.length ? raw[maximum[maxHead]] : null;
		if (value !== null) addExtrema(index, value);
		const min = minHead < minimum.length ? raw[minimum[minHead]] : null;
		const max = maxHead < maximum.length ? raw[maximum[maxHead]] : null;
		if (sampleCount && min === max) {
			mean = min;
			m2 = 0;
		}
		if (revisable) moments[index] = { mean, m2, sampleCount };
		const average = sampleCount ? mean : null;
		const std = sampleCount ? Math.sqrt(Math.max(0, m2) / sampleCount) : null;
		const zScore = value === null ? null : std > 0 ? (value - mean) / std : 0;
		return {
			min,
			max,
			average,
			std,
			zScore,
			previousMin,
			previousMax,
			sampleCount,
		};
	};
}
