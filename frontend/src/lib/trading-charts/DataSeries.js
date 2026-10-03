import { CHART_HISTORY_MINUTES, TRADE_DELTA_FIELDS, tradeDeltaToBar } from '../utils/rollingCvd.js';
import { DERIVATIVE_FIELDS } from '../protocol/marketDataClient.js';

const INDICATOR_FIELDS = [
	...TRADE_DELTA_FIELDS,
	...DERIVATIVE_FIELDS,
	'openInterest',
	'openInterestOhlc',
	'perpCvd',
	'spotCvd',
	'vwap',
	'bandStd',
	'upperBand',
	'lowerBand',
	'innerUpperBand',
	'innerLowerBand'
];

function timeOf(bar) {
	return bar?.time ?? bar?.openTime ?? bar?.candle_open_time ?? null;
}

function copyProvided(target, source) {
	for (const field of INDICATOR_FIELDS) {
		if (source[field] !== undefined) target[field] = source[field];
	}
}

export class DataSeries {
	constructor(options = {}) {
		this.maxLength = options.maxLength || CHART_HISTORY_MINUTES;
		this.data = [];
		this.timeIndex = new Map();
		this.fields = new Set(['time', 'open', 'high', 'low', 'close', 'volume']);
		this.updateCallbacks = [];
		this.revision = 0;
	}

	get bars() {
		return this.data;
	}
	get length() {
		return this.data.length;
	}

	getBarByTime(time) {
		const index = this.timeIndex.get(time);
		return index === undefined ? null : this.data[index];
	}

	loadBars(bars, autoFillGaps = false) {
		this.clear();
		// Bulk history is already a snapshot; avoid rebuilding the index for every minute.
		const unique = new Map();
		for (const bar of bars) {
			const time = timeOf(bar);
			if (!Number.isFinite(time)) continue;
			const row = { ...bar, time };
			for (const field of INDICATOR_FIELDS) row[field] = bar[field] ?? null;
			unique.set(time, row);
		}
		this.data = [...unique.values()].sort((a, b) => a.time - b.time).slice(-this.maxLength);
		this.rebuildTimeIndex();
		for (const bar of this.data) this.trackFields(bar);
		if (autoFillGaps) this.fillGaps();
		this.notifyUpdate('loadBars', -1);
	}

	updateLastBar(bar) {
		return this.addBar(bar, true);
	}

	addBar(bar, mergeRange = false) {
		const time = timeOf(bar);
		if (!Number.isFinite(time)) return null;
		const index = this.timeIndex.get(time);
		if (index !== undefined) {
			const current = this.data[index];
			current.open = bar.open ?? current.open;
			current.high = mergeRange
				? Math.max(current.high, bar.high ?? current.high)
				: (bar.high ?? current.high);
			current.low = mergeRange
				? Math.min(current.low, bar.low ?? current.low)
				: (bar.low ?? current.low);
			current.close = bar.close ?? current.close;
			current.volume = bar.volume ?? current.volume ?? 0;
			copyProvided(current, bar);
			this.trackFields(current);
			this.notifyUpdate('updateBar', index);
			return index;
		}

		const newBar = {
			time,
			open: bar.open,
			high: bar.high,
			low: bar.low,
			close: bar.close,
			volume: bar.volume ?? 0
		};
		for (const field of INDICATOR_FIELDS) newBar[field] = bar[field] ?? null;
		const insertionIndex = this.findInsertIndex(time);
		this.data.splice(insertionIndex, 0, newBar);
		if (this.data.length > this.maxLength) this.data.shift();
		this.rebuildTimeIndex();
		this.trackFields(newBar);
		const finalIndex = this.timeIndex.get(time) ?? -1;
		this.notifyUpdate('newBar', finalIndex);
		return finalIndex;
	}

	updateIndicator(time, indicatorName, value) {
		return this.updateIndicators(time, { [indicatorName]: value });
	}

	updateIndicators(time, indicators) {
		const index = this.timeIndex.get(time);
		if (index === undefined) return null;
		Object.assign(this.data[index], indicators);
		for (const key of Object.keys(indicators)) this.fields.add(key);
		this.notifyUpdate('updateIndicators', index);
		return index;
	}

	getBar(index) {
		return this.data[index] || null;
	}
	getLastBar() {
		return this.data[this.data.length - 1] || null;
	}

	getVisibleBars(startTime, endTime) {
		if (!Number.isFinite(startTime) || !Number.isFinite(endTime)) return this.data;
		return this.data.filter((bar) => bar.time >= startTime && bar.time <= endTime);
	}

	getIndicatorData(indicatorName) {
		return this.data
			.filter((bar) => bar[indicatorName] !== null && bar[indicatorName] !== undefined)
			.map((bar) => ({ time: bar.time, value: bar[indicatorName] }));
	}

	clear() {
		this.data = [];
		this.timeIndex.clear();
		this.fields = new Set(['time', 'open', 'high', 'low', 'close', 'volume']);
		this.notifyUpdate('clear', -1);
	}

	loadHistoricalData(rows) {
		const bars = rows.map((row) => ({
			time: timeOf(row),
			...tradeDeltaToBar(row.trade_delta, timeOf(row)),
			open: row.candle?.open ?? row.open,
			high: row.candle?.high ?? row.high,
			low: row.candle?.low ?? row.low,
			close: row.candle?.close ?? row.close,
			volume: row.candle?.volume ?? row.volume ?? 0,
			openInterestOhlc: row.open_interest_ohlc ?? row.openInterestOhlc ?? null,
			openInterest: row.open_interest ?? row.openInterest ?? null,
			perpCvd: row.cumulative_perp_volume_delta ?? row.perpCvd ?? null,
			spotCvd: row.cumulative_spot_volume_delta ?? row.spotCvd ?? null,
			vwap: row.bands?.vwap ?? row.vwap ?? null,
			bandStd: row.bands?.std ?? row.bandStd ?? null,
			upperBand: row.bands?.outer_upper ?? row.upperBand ?? null,
			lowerBand: row.bands?.outer_lower ?? row.lowerBand ?? null,
			innerUpperBand: row.bands?.inner_upper ?? row.innerUpperBand ?? null,
			innerLowerBand: row.bands?.inner_lower ?? row.innerLowerBand ?? null
		}));
		this.loadBars(bars);
	}

	findInsertIndex(time) {
		let left = 0;
		let right = this.data.length;
		while (left < right) {
			const middle = Math.floor((left + right) / 2);
			if (this.data[middle].time < time) left = middle + 1;
			else right = middle;
		}
		return left;
	}

	rebuildTimeIndex() {
		this.timeIndex.clear();
		this.data.forEach((bar, index) => this.timeIndex.set(bar.time, index));
	}

	fillGaps(intervalMs = 60000) {
		if (this.data.length < 2) return;
		const filled = [this.data[0]];
		for (let index = 1; index < this.data.length; index += 1) {
			const current = this.data[index];
			const previous = filled[filled.length - 1];
			for (let time = previous.time + intervalMs; time < current.time; time += intervalMs) {
				const placeholder = {
					time,
					open: previous.close,
					high: previous.close,
					low: previous.close,
					close: previous.close,
					volume: 0,
					isPlaceholder: true,
					openInterest: null,
					openInterestOhlc: null,
					perpCvd: previous.perpCvd,
					spotCvd: previous.spotCvd
				};
				for (const field of INDICATOR_FIELDS) {
					if (!(field in placeholder))
						placeholder[field] = TRADE_DELTA_FIELDS.includes(field)
							? null
							: (previous[field] ?? null);
				}
				filled.push(placeholder);
			}
			filled.push(current);
		}
		this.data = filled.slice(-this.maxLength);
		this.rebuildTimeIndex();
		this.notifyUpdate('fillGaps', -1);
	}

	onUpdate(callback) {
		this.updateCallbacks.push(callback);
		return () => {
			this.updateCallbacks = this.updateCallbacks.filter((item) => item !== callback);
		};
	}

	notifyUpdate(type, index) {
		this.revision++;
		for (const callback of this.updateCallbacks) callback(type, index, this);
	}

	trackFields(bar) {
		for (const [key, value] of Object.entries(bar)) {
			if (value !== null && value !== undefined) this.fields.add(key);
		}
	}

	getTimeRange() {
		if (this.data.length === 0) return null;
		return { start: this.data[0].time, end: this.data[this.data.length - 1].time };
	}
}
