import { bandPeriodStart } from './bandSession.js';
import { TIMEFRAMES } from '../market/timeframes.js';

/** Legacy wire input; chart VWAP bands no longer consume OI-weighted moments. */
export function normalizeBandMoment(moment) {
	if (
		!moment ||
		!['weight', 'weighted_price', 'weighted_squared', 'multiplier'].every(
			(field) => Number.isFinite(moment[field]) && moment[field] > 0
		)
	)
		return null;
	const mean = moment.weighted_price / moment.weight;
	const second = moment.weighted_squared / moment.weight;
	if (!Number.isFinite(mean) || !Number.isFinite(second) || second < mean * mean * (1 - 1e-12))
		return null;
	return { ...moment };
}

export const VWAP_BAND_MULTIPLIER = 2.5;
const emptyState = () => ({ weight: 0, mean: 0, m2: 0, observedFrom: null, partial: false });

/**
 * Calendar-anchored HLC3 VWAP and volume-weighted population deviation, using displayed candles.
 * The existing candle volume is quote notional. OI, server bands and OI moments are never weights.
 * Replacing the forming candle starts from its saved prefix, so updates do not double-count it.
 */
export class CalendarBands {
	constructor(timeframe, { sessionAnchor } = {}) {
		this.timeframe = timeframe;
		this.sessionAnchor = sessionAnchor;
		this.lastTime = -Infinity;
		this.session = null;
		this.before = emptyState();
		this.after = emptyState();
		this.values = new Map();
	}

	update(bar) {
		if (bar.time < this.lastTime)
			throw new Error('Older band inputs require rebuilding calendar bands');
		const bandTime = bar.bandTime ?? bar.time;
		const session = bandPeriodStart(bandTime, this.timeframe, this.sessionAnchor);
		if (bar.time !== this.lastTime || session !== this.session) {
			this.before = session === this.session ? { ...this.after } : emptyState();
			if (
				bar.time !==
				(session === this.session ? this.lastTime + TIMEFRAMES[this.timeframe] * 1000 : session)
			)
				this.before.partial = true;
		}
		const state = this.before;
		const valid =
			[bar.high, bar.low, bar.close].every((value) => Number.isFinite(value) && value > 0) &&
			bar.high >= Math.max(bar.low, bar.close) &&
			bar.low <= bar.close &&
			Number.isFinite(bar.volume) &&
			bar.volume >= 0;
		this.after = { ...state, partial: state.partial || bar.bandInputPartial === true };
		if (valid && bar.volume > 0) {
			const price = (bar.high + bar.low + bar.close) / 3;
			const total = state.weight + bar.volume;
			const delta = price - state.mean;
			const mean = state.mean + (delta * bar.volume) / total;
			this.after = {
				weight: total,
				mean,
				m2: state.m2 + bar.volume * delta * (price - mean),
				observedFrom: state.observedFrom ?? bar.time,
				partial: this.after.partial
			};
		} else if (!valid) this.after.partial = true;
		const center = valid && this.after.weight > 0 ? this.after.mean : null;
		const std = center === null ? null : Math.sqrt(Math.max(0, this.after.m2 / this.after.weight));
		const span = std === null ? null : std * VWAP_BAND_MULTIPLIER;
		const result = {
			bandTime,
			bandSessionStart: session,
			bandObservedFrom: this.after.observedFrom,
			bandPartial: this.after.partial,
			vwap: center,
			bandStd: std,
			upperBand: center === null ? null : center + span,
			lowerBand: center === null ? null : center - span,
			innerUpperBand: center === null ? null : center + span / 2,
			innerLowerBand: center === null ? null : center - span / 2
		};
		this.lastTime = bar.time;
		this.session = session;
		this.values.set(bar.time, result);
		return result;
	}
}
