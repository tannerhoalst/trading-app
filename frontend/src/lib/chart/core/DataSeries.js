import { CHART_HISTORY_MINUTES } from '../../market/retention.js';
import { TRADE_DELTA_FIELDS } from '../../../../../packages/market-features/contract.js';
import { FUNDING_FIELDS } from '../../market/barFields.js';

const INDICATOR_FIELDS = [
	...TRADE_DELTA_FIELDS,
	...FUNDING_FIELDS,
	'openInterest',
	'openInterestOhlc',
	'openInterestZScore',
	'rollingBands',
	'hurstExponent',
	'closed',
	'rollingCvd'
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

	applyPatch(bars, removed = []) {
		const deleted = new Set(removed);
		const structural =
			removed.some((time) => this.timeIndex.has(time)) ||
			bars.some((bar) => !this.timeIndex.has(bar.time));
		const indices = [];
		if (structural) {
			const updates = new Map(bars.map((bar) => [bar.time, bar]));
			this.data = this.data
				.filter((bar) => !deleted.has(bar.time))
				.map((bar) => {
					const next = updates.get(bar.time);
					updates.delete(bar.time);
					return next ?? bar;
				});
			this.data.push(...updates.values());
			this.data.sort((a, b) => a.time - b.time);
			this.data = this.data.slice(-this.maxLength);
			this.rebuildTimeIndex();
		} else {
			for (const bar of bars) {
				const index = this.timeIndex.get(bar.time);
				this.data[index] = bar;
				indices.push(index);
			}
		}
		this.lastPatch = { structural, indices };
		this.notifyUpdate('patch', -1);
		return structural;
	}

	updateLastBar(bar) {
		return this.addBar(bar);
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
					rollingBands: null,
					rollingCvd: null,
					openInterest: null,
					openInterestOhlc: null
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
		if (type !== 'patch') this.lastPatch = null;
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
