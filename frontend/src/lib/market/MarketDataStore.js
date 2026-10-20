// @ts-check
import { aggregateCandles, DEFAULT_TIMEFRAME, getIntervalStart, TIMEFRAMES } from './timeframes.js';
import { historicalRowToBar, liveMessageToPatch } from './protocol.js';
import { mergeHistoricalAndLiveBars } from './history.js';
import { toEpochMilliseconds } from '../shared/timestamp.js';
import { CHART_HISTORY_MINUTES, PRICE_HISTORY_MINUTES } from './retention.js';
import { CalendarBands } from '../indicators/calendarBands.js';
import { RollingBands } from '../indicators/rollingBands.js';
import { rollingCvd } from '../indicators/rollingCvd.js';
import { flowExhaustion } from '../indicators/flowExhaustion.js';

/**
 * Canonical minute data. History is replaceable; live patches contain only fields
 * actually received on the current connection, never a copied history snapshot.
 * Renderers receive derived bars and do not own reconciliation or retention.
 */
export class MarketDataStore {
	constructor({
		maxMinutes = PRICE_HISTORY_MINUTES,
		pendingTtlMs = 300_000,
		maxPending = 2048,
		now = Date.now
	} = {}) {
		this.maxMinutes = maxMinutes;
		this.pendingTtlMs = pendingTtlMs;
		this.maxPending = maxPending;
		this.now = now;
		/** @type {Map<number, import('./types').MarketBar>} */
		this.minutes = new Map();
		/** @type {Map<number, import('./types').LivePatch>} */
		this.live = new Map();
		/** @type {Map<number, {values: import('./types').LivePatch, receivedAt: number}>} */
		this.pending = new Map();
		this.timeframe = DEFAULT_TIMEFRAME;
		/** @type {Map<number, import('./types').MarketBar>} */
		this.aggregates = new Map();
		this.latestTime = -Infinity;
		this.calendarBands = null;
		this.rollingBands = null;
		this.bandSessionAnchor = undefined;
		/** @type {Map<number, import('./types').MarketBar>} */
		this.cvdHistory = new Map();
	}

	beginConnection() {
		// The reconnect snapshot is authoritative for the preceding connection.
		// Retain displayed rows until it arrives, but release old live precedence.
		this.live.clear();
		this.pending.clear();
	}

	get bars() {
		return [...this.aggregates.values()].sort((a, b) => a.time - b.time);
	}

	get displayStart() {
		return getIntervalStart(this.latestTime - (CHART_HISTORY_MINUTES - 1) * 60_000, this.timeframe);
	}

	setTimeframe(timeframe) {
		if (!TIMEFRAMES[timeframe]) throw new Error(`Unsupported timeframe: ${timeframe}`);
		this.timeframe = timeframe;
		return this.rebuild();
	}

	setBandSessionAnchor(sessionAnchor) {
		if (!Number.isFinite(sessionAnchor) || this.bandSessionAnchor === sessionAnchor) return null;
		this.bandSessionAnchor = sessionAnchor;
		return this.timeframe === '5m' ? this.rebuild() : null;
	}

	/** @returns {import('./types').ChartChange} */
	rebuild() {
		const minutes = [...this.minutes.values()].sort((a, b) => a.time - b.time);
		this.calendarBands = new CalendarBands(this.timeframe, {
			sessionAnchor: this.bandSessionAnchor
		});
		this.rollingBands = new RollingBands();
		this.aggregates = new Map();
		const history = aggregateCandles(minutes, this.timeframe);
		this.cvdHistory = new Map(history.map((bar) => [bar.time, bar]));
		const cvd = rollingCvd(history);
		const exhaustion = flowExhaustion(history, TIMEFRAMES[this.timeframe] * 1000);
		for (const [index, bar] of history.entries()) {
			// Warm both rolling indicators before exposing any chart candles.
			const rollingBands = this.rollingBands.update(bar);
			if (bar.time < this.displayStart) continue;
			this.aggregates.set(bar.time, {
				...bar,
				...this.calendarBands.update(bar),
				rollingBands,
				rollingCvd: cvd[index],
				flowExhaustion: exhaustion[index]
			});
		}
		return { kind: 'replace', bars: this.bars };
	}

	prune() {
		const cutoff = this.latestTime - this.maxMinutes * 60_000;
		let removed = false;
		for (const time of this.minutes.keys()) {
			if (time <= cutoff) {
				this.minutes.delete(time);
				this.live.delete(time);
				removed = true;
			}
		}
		for (const [time, item] of this.pending) {
			if (time <= cutoff || this.now() - item.receivedAt >= this.pendingTtlMs)
				this.pending.delete(time);
		}
		while (this.pending.size > this.maxPending)
			this.pending.delete(this.pending.keys().next().value);
		// Advance the displayed window even if the older price buffer is not full yet.
		if ([...this.aggregates.keys()].some((time) => time < this.displayStart)) removed = true;
		return removed;
	}

	applyHistory(rows) {
		// Validate the entire snapshot before mutating state.
		const incoming = rows.map((row) =>
			historicalRowToBar({
				...row,
				candle_open_time: toEpochMilliseconds(row.candle_open_time)
			})
		);
		for (const bar of incoming) {
			if (bar.time % 60_000 !== 0)
				throw new Error('Market candle timestamp must be aligned to a minute');
		}
		const historical = new Map(this.minutes);
		for (const bar of incoming) historical.set(bar.time, bar);
		const pending = new Map(
			[...this.pending]
				.filter(([, entry]) => this.now() - entry.receivedAt < this.pendingTtlMs)
				.map(([time, entry]) => [time, entry.values])
		);
		const merged = mergeHistoricalAndLiveBars(
			[...historical.values()],
			[...this.live.values()],
			pending
		);
		for (const [time, entry] of this.pending) {
			if (
				!pending.has(time) &&
				historical.has(time) &&
				this.now() - entry.receivedAt < this.pendingTtlMs
			) {
				this.live.set(time, { ...this.live.get(time), time, ...entry.values });
				this.pending.delete(time);
			}
		}
		this.minutes = new Map(merged.map((bar) => [bar.time, bar]));
		for (const bar of incoming) this.latestTime = Math.max(this.latestTime, bar.time);
		this.prune();
		return this.rebuild();
	}

	/** @returns {import('./types').ChartChange | null} */
	applyMessage(message) {
		this.prune();
		if (message.type === 'historical') {
			if (!Array.isArray(message.data)) throw new Error('Historical data must be an array');
			return this.applyHistory(message.data);
		}
		const patch = liveMessageToPatch(message);
		if (!patch) return null;
		const { time } = patch;
		if (time <= this.latestTime - this.maxMinutes * 60_000) return null;
		if (message.type !== 'candle' && !this.minutes.has(time)) {
			this.pending.set(time, {
				values: { ...this.pending.get(time)?.values, ...patch },
				receivedAt: this.now()
			});
			this.prune();
			return null;
		}
		const values = { ...patch, ...this.pending.get(time)?.values };
		this.pending.delete(time);
		this.live.set(time, { ...this.live.get(time), ...values });
		this.minutes.set(time, { ...this.minutes.get(time), ...values });
		this.latestTime = Math.max(this.latestTime, time);
		if (this.prune()) return this.rebuild();
		// Rebuild only the bucket affected by this update (including old corrections).
		const start = getIntervalStart(time, this.timeframe);
		// Price/volume and CVD corrections affect subsequent rolling results. Other
		// indicators can retain their cached band and CVD snapshots.
		if (
			!this.calendarBands ||
			(start < this.calendarBands.lastTime &&
				(message.type === 'candle' ||
					message.type === 'cvd' ||
					!this.calendarBands.values.has(start)))
		)
			return this.rebuild();
		const end = start + TIMEFRAMES[this.timeframe] * 1000;
		const bucket = [];
		for (let minute = start; minute < end; minute += 60_000) {
			const bar = this.minutes.get(minute);
			if (bar) bucket.push(bar);
		}
		const bar = aggregateCandles(bucket, this.timeframe)[0];
		if (!bar) return null;
		Object.assign(
			bar,
			start >= this.calendarBands.lastTime
				? this.calendarBands.update(bar)
				: this.calendarBands.values.get(start)
		);
		bar.rollingBands =
			start >= this.rollingBands.lastTime
				? this.rollingBands.update(bar)
				: this.rollingBands.values.get(start);
		this.cvdHistory.set(start, bar);
		// Only the latest CVD score changes on a live replacement. Older corrections rebuild above.
		bar.rollingCvd =
			message.type === 'cvd' || message.type === 'candle' || !this.aggregates.has(start)
				? rollingCvd([...this.cvdHistory.values()]).at(-1)
				: this.aggregates.get(start).rollingCvd;
		bar.flowExhaustion =
			message.type === 'cvd' || message.type === 'candle' || !this.aggregates.has(start)
				? flowExhaustion([...this.cvdHistory.values()], TIMEFRAMES[this.timeframe] * 1000).at(-1)
				: this.aggregates.get(start).flowExhaustion;
		this.aggregates.set(start, bar);
		return { kind: 'update', bars: [bar] };
	}
}
