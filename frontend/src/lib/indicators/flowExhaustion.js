// Experimental setup detector, not a forecast. All windows are trailing and
// every score uses only information available at that candle's close.
export const FLOW_EXHAUSTION_DEFAULTS = {
	flowMinutes: 60,
	priceMinutes: 360,
	baselineMinutes: 4320,
	warmupMinutes: 720,
	flowThreshold: 1,
	priceThreshold: 1,
	minimumSpread: 0.03,
	spreadDeviationFloor: 0.03,
	confirmationMinutes: 30,
	cooldownMinutes: 60
};

const clamp = (value, low, high) => Math.max(low, Math.min(high, value));

/**
 * One-hour delta/volume per market, standardized against the preceding three
 * days, gated by price distance from a six-hour volume-weighted mean. At coarse
 * timeframes use at least 3 flow, 12 price and 48 baseline candles.
 * Missing denominators are unavailable, never zero or candle-volume substitutes.
 * `signal` is a close-based candidate: render it only once a newer candle exists.
 */
export function flowExhaustion(bars, intervalMs = 300_000, options = {}) {
	const settings = { ...FLOW_EXHAUSTION_DEFAULTS, ...options };
	if (!Number.isFinite(intervalMs) || intervalMs <= 0) throw new Error('Invalid flow interval');
	const count = (minutes, minimum) => Math.max(minimum, Math.ceil((minutes * 60_000) / intervalMs));
	const flowBars = count(settings.flowMinutes, 3);
	const priceBars = count(settings.priceMinutes, 12);
	const baselineBars = count(settings.baselineMinutes, 48);
	const warmupBars = Math.min(baselineBars, count(settings.warmupMinutes, 24));
	const confirmationBars = count(settings.confirmationMinutes, 3);
	const cooldownBars = count(settings.cooldownMinutes, 3);
	const spotCompareBars = Math.max(1, Math.floor(flowBars / 2));
	const flowInputs = [];
	const priceInputs = [];
	const spreads = [];
	const results = [];
	let flowSum = [0, 0, 0, 0];
	let priceSum = [0, 0, 0, 0];
	let flowCount = 0;
	let priceCount = 0;
	let baselineCount = 0;
	let baselineSum = 0;
	let baselineSquared = 0;
	let segmentStart = 0;
	let pending = null;
	let cooldownUntil = -1;
	let previousSetup = 0;
	const add = (sum, values, sign) => {
		if (values) for (let k = 0; k < sum.length; k++) sum[k] += sign * values[k];
	};
	for (let i = 0; i < bars.length; i++) {
		const bar = bars[i];
		if (i && bar.time - bars[i - 1].time !== intervalMs) {
			flowSum = [0, 0, 0, 0];
			priceSum = [0, 0, 0, 0];
			flowCount = priceCount = baselineCount = baselineSum = baselineSquared = 0;
			segmentStart = i;
			pending = null;
			previousSetup = 0;
		}
		const validFlow =
			[bar.perpDelta, bar.spotDelta, bar.perpVolume, bar.spotVolume].every(Number.isFinite) &&
			bar.perpVolume >= Math.abs(bar.perpDelta) &&
			bar.spotVolume >= Math.abs(bar.spotDelta);
		const input = validFlow ? [bar.perpDelta, bar.spotDelta, bar.perpVolume, bar.spotVolume] : null;
		flowInputs.push(input);
		add(flowSum, input, 1);
		flowCount += Number(!!input);
		if (i - flowBars >= segmentStart) {
			add(flowSum, flowInputs[i - flowBars], -1);
			flowCount -= Number(!!flowInputs[i - flowBars]);
		}
		const typical = (bar.high + bar.low + bar.close) / 3;
		const trueRange = Math.max(
			bar.high - bar.low,
			i > segmentStart ? Math.abs(bar.high - bars[i - 1].close) : 0,
			i > segmentStart ? Math.abs(bar.low - bars[i - 1].close) : 0
		);
		const priceInput =
			// Use the primary exchange's actual candle turnover for its price VWAP.
			// It is independent of cross-venue flow coverage and is never used as
			// a substitute denominator for spot/perp pressure.
			typical > 0 && Number.isFinite(trueRange) && Number.isFinite(bar.volume) && bar.volume > 0
				? [bar.volume, bar.volume * typical, bar.volume * typical ** 2, trueRange]
				: null;
		priceInputs.push(priceInput);
		add(priceSum, priceInput, 1);
		priceCount += Number(!!priceInput);
		if (i - priceBars >= segmentStart) {
			add(priceSum, priceInputs[i - priceBars], -1);
			priceCount -= Number(!!priceInputs[i - priceBars]);
		}
		const available = flowCount === flowBars && flowSum[2] > 0 && flowSum[3] > 0;
		const perpPressure = available ? clamp(flowSum[0] / flowSum[2], -1, 1) : null;
		const spotPressure = available ? clamp(flowSum[1] / flowSum[3], -1, 1) : null;
		const spread = available ? perpPressure - spotPressure : null;
		// Exclude the current observation from the reference distribution.
		const mean = baselineCount ? baselineSum / baselineCount : 0;
		const deviation = Math.max(
			settings.spreadDeviationFloor,
			Math.sqrt(Math.max(0, baselineSquared / Math.max(1, baselineCount) - mean ** 2))
		);
		const flowZ = available && baselineCount >= warmupBars ? (spread - mean) / deviation : null;
		const priceReady = priceCount === priceBars && priceSum[0] > 0;
		const vwap = priceReady ? priceSum[1] / priceSum[0] : null;
		const priceDeviation = priceReady
			? Math.max(
					Math.sqrt(Math.max(0, priceSum[2] / priceSum[0] - vwap ** 2)),
					priceSum[3] / priceBars,
					vwap * 0.00001
				)
			: null;
		const priceZ = priceReady ? (bar.close - vwap) / priceDeviation : null;
		const ready = Number.isFinite(flowZ) && Number.isFinite(priceZ);
		const oldSpot =
			i - spotCompareBars >= segmentStart ? results[i - spotCompareBars]?.spotPressure : null;
		const spotSupportsBuy =
			available &&
			(spotPressure >= -0.03 || (Number.isFinite(oldSpot) && spotPressure > oldSpot + 0.02));
		const spotSupportsSell =
			available &&
			(spotPressure <= 0.03 || (Number.isFinite(oldSpot) && spotPressure < oldSpot - 0.02));
		let direction = 0;
		if (ready) {
			if (
				flowZ <= -settings.flowThreshold &&
				priceZ <= -settings.priceThreshold &&
				spread <= -settings.minimumSpread &&
				perpPressure < 0 &&
				spotSupportsBuy
			)
				direction = -1;
			if (
				flowZ >= settings.flowThreshold &&
				priceZ >= settings.priceThreshold &&
				spread >= settings.minimumSpread &&
				perpPressure > 0 &&
				spotSupportsSell
			)
				direction = 1;
		}
		const strength = direction
			? clamp(0.45 + 0.25 * (Math.min(Math.abs(flowZ), Math.abs(priceZ)) - 1), 0.45, 1)
			: 0;
		let signal = null;
		if (!ready || (pending && i - pending.index > confirmationBars)) pending = null;
		if (pending && i > pending.index && i >= 3) {
			const prior = bars.slice(i - 3, i);
			const buy = pending.direction < 0;
			const priceBreak = buy
				? bar.close > Math.max(...prior.map((b) => b.high))
				: bar.close < Math.min(...prior.map((b) => b.low));
			const flowTurn = buy
				? spread > pending.spread + settings.minimumSpread
				: spread < pending.spread - settings.minimumSpread;
			if (priceBreak && flowTurn) {
				signal = buy ? 'buy' : 'sell';
				pending = null;
				cooldownUntil = i + cooldownBars;
			}
		}
		if (direction && direction !== previousSetup && i > cooldownUntil) {
			pending = { index: i, direction, spread };
		}
		previousSetup = direction;
		results.push({
			time: bar.time,
			score: ready ? direction * strength : null,
			perpPressure,
			spotPressure,
			spread,
			flowZ,
			priceZ,
			vwap,
			signal,
			status: ready ? 'ready' : available ? 'warming' : 'unavailable'
		});
		spreads.push(spread);
		if (Number.isFinite(spread)) {
			baselineCount++;
			baselineSum += spread;
			baselineSquared += spread ** 2;
		}
		if (i - baselineBars >= segmentStart && Number.isFinite(spreads[i - baselineBars])) {
			const expired = spreads[i - baselineBars];
			baselineCount--;
			baselineSum -= expired;
			baselineSquared -= expired ** 2;
		}
	}
	return results;
}
