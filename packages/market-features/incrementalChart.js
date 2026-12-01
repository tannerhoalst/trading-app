// One cache per subscribed market/timeframe in the supervised publisher. Replay remains stateless.
import { aggregateCandles, getIntervalStart } from "./timeframes.js";
import { TIMEFRAMES, CHART_HISTORY_MINUTES } from "./contract.js";
import { openInterestClose } from "./openInterest.js";
import { decisionFromBars, decisionVector } from "./index.js";
import { cvdSeries, CVD_WINDOW_BARS } from "./rollingCvd.js";
import { rollingDistribution } from "./rollingDistribution.js";
import { rollingHurst, HURST_WINDOW } from "./hurst.js";
import { RollingBands, ROLLING_BAND_WINDOW } from "./rollingBands.js";
import { calculateUsSessionRanges } from "./usSessionRange.js";

function affected(ranges, start, end) {
	const last = ranges.at(-1);
	if (last && last.end >= start) last.end = Math.max(last.end, end);
	else ranges.push({ start, end });
}

export class IncrementalChart {
	constructor(timeframe) {
		this.timeframe = timeframe;
		this.duration = TIMEFRAMES[timeframe] * 1000;
		this.aggregates = new Map();
		this.bars = [];
		this.times = [];
		this.sessionDays = new Map();
		this.oi = rollingDistribution(CVD_WINDOW_BARS, true);
		this.cvd = cvdSeries(CVD_WINDOW_BARS, true);
		this.bandState = new RollingBands();
		this.lastBandIndex = -1;
	}

	update(minutes, changedMinutes, snapshot, latest, latestClosed) {
		const cutoff = snapshot.as_of_ms;
		const dirty = new Set();
		for (const time of changedMinutes)
			dirty.add(getIntervalStart(time, this.timeframe));
		const tail = this.bars.at(-1);
		if (tail && tail.closed !== tail.time + this.duration <= cutoff)
			dirty.add(tail.time);
		let structural = false;
		for (const time of dirty) {
			const bucket = [];
			for (let t = time; t < time + this.duration; t += 60_000)
				if (minutes.has(t)) bucket.push(minutes.get(t));
			structural ||= this.aggregates.has(time) !== bucket.length > 0;
			if (bucket.length)
				this.aggregates.set(
					time,
					aggregateCandles(bucket, this.timeframe, cutoff)[0],
				);
			else this.aggregates.delete(time);
		}
		if (structural)
			this.times = [...this.aggregates.keys()].sort((a, b) => a - b);
		this.work = {
			buckets: dirty.size,
			oi: 0,
			cvd: 0,
			bands: 0,
			hurst: 0,
		};
		const from = Math.max(
			0,
			getIntervalStart(
				(latest ?? cutoff) - (CHART_HISTORY_MINUTES - 1) * 60_000,
				this.timeframe,
			),
		);
		if (dirty.size || from !== this.display?.from_ms)
			this.repair(dirty, from, structural);
		const decision = decisionVector(
			decisionFromBars(
				snapshot,
				this.timeframe,
				cutoff,
				latestClosed,
				this.closed,
			),
		);
		return { ...this.display, decision };
	}

	repair(dirty, from, structural) {
		const previous = this.bars;
		const previousIndex =
			structural && this.timeframe === "5m"
				? new Map(previous.map((bar, i) => [bar.time, i]))
				: null;
		const bars = this.times.map((time, i) => {
			const old = previous[i];
			if (old?.time === time && !dirty.has(time)) return old;
			return {
				...this.aggregates.get(time),
				rollingBands: old?.rollingBands,
				rollingCvd: old?.rollingCvd,
				openInterestZScore: old?.openInterestZScore,
                openInterestSampleCount: old?.openInterestSampleCount,
				hurstExponent:
					(previousIndex ? previous[previousIndex.get(time)] : old)
						?.hurstExponent ?? null,
			};
		});
		const n = bars.length;
		const bands = [],
			oi = [],
			hurst = [],
			flow = [];
		let firstPrice = n;
		for (let i = 0; i < n; i++) {
			const bar = bars[i],
				old = previous[i];
			if (
				bar === old &&
				(!previousIndex || bars[i - 1]?.time === previous[i - 1]?.time)
			)
				continue;
			const moved = old?.time !== bar.time;
			if (
				moved ||
				bar.bandInput?.high !== old.bandInput?.high ||
				bar.bandInput?.low !== old.bandInput?.low ||
				bar.bandInput?.close !== old.bandInput?.close ||
				bar.bandInput?.volume !== old.bandInput?.volume ||
				bar.bandInputPartial !== old.bandInputPartial
			)
				affected(bands, i, Math.min(n, i + ROLLING_BAND_WINDOW));
			if (
				moved ||
				bar.open !== old.open ||
				bar.high !== old.high ||
				bar.low !== old.low ||
				bar.close !== old.close ||
				bar.volume !== old.volume
			)
				firstPrice = Math.min(firstPrice, i);
			if (moved || openInterestClose(bar) !== openInterestClose(old)) {
				// At the next scheduled moment rebuild after expiration the unchanged suffix is exact again.
				const end =
					Math.ceil((i + CVD_WINDOW_BARS) / CVD_WINDOW_BARS) * CVD_WINDOW_BARS;
				affected(oi, i, Math.min(n, end));
			}
			if (
				moved ||
				bar.spotDelta !== old.spotDelta ||
				bar.perpDelta !== old.perpDelta
			)
				affected(flow, i, n); // Cumulative levels and decision features depend on this prefix.
			else if (bar.deltaComplete !== old.deltaComplete)
				affected(flow, i, Math.min(n, i + CVD_WINDOW_BARS));
			if (this.timeframe === "5m") {
				const priorIndex = previousIndex ? previousIndex.get(bar.time) : i;
				const prior = previous[priorIndex];
				// Hurst uses contiguous prices by time; inserting/evicting a slot only affects windows crossing that boundary.
				if (
					!prior ||
					bars[i - 1]?.time !== previous[priorIndex - 1]?.time ||
					bar.closed !== prior.closed ||
					(bar.closed &&
						(bar.close !== prior.close ||
							bar.coverage.priceComplete !== prior.coverage.priceComplete))
				)
					affected(hurst, i, Math.min(n, i + HURST_WINDOW));
			}
		}
		const writable = (i) => {
			if (bars[i] === previous[i]) bars[i] = { ...bars[i] };
			return bars[i];
		};
		for (const { start, end } of oi)
			for (let i = start; i < end; i++) {
				const stats = this.oi(openInterestClose(bars[i]), i);
                const bar = writable(i);
                bar.openInterestZScore = stats.zScore;
                bar.openInterestSampleCount = stats.sampleCount;
				this.work.oi++;
			}
		for (const { start, end } of flow)
			for (let i = start; i < end; i++) {
				writable(i).rollingCvd = this.cvd(bars, i);
				this.work.cvd++;
			}
		for (const { start, end } of bands) {
			// Replacing the last leaf or appending is cheap. For older repairs seed the tree
			// with a full preceding window aligned to its original ring positions.
			const appending =
				start === this.lastBandIndex + 1 &&
				(!start || this.bandState.lastTime === bars[start - 1].time);
			const replacing =
				start === this.lastBandIndex &&
				this.bandState.lastTime === bars[start].time;
			if (!appending && !replacing) {
				this.bandState = new RollingBands();
				const seed = Math.max(
					0,
					(Math.floor(start / ROLLING_BAND_WINDOW) - 1) * ROLLING_BAND_WINDOW,
				);
				for (let i = seed; i < start; i++)
					this.bandState.update(bars[i], bars[i].bandInput);
			}
			for (let i = start; i < end; i++) {
				writable(i).rollingBands = this.bandState.update(
					bars[i],
					bars[i].bandInput,
				);
				this.work.bands++;
			}
			this.lastBandIndex = end - 1;
		}
		for (const range of hurst) {
			const { end } = range;
			let start = range.start;
			while (start < end && start < HURST_WINDOW - 1)
				writable(start++).hurstExponent = null;
			if (start === end) continue;
			const seed = start - HURST_WINDOW + 1;
			if (end === start + 1 && !bars[start].closed)
				writable(start).hurstExponent = null;
			else {
				const values = rollingHurst(bars.slice(seed, end));
				for (let i = start; i < end; i++)
					writable(i).hurstExponent = values[i - seed];
				this.work.hurst += end - start;
			}
		}
		this.bars = bars;
		const count = n - (n && !bars.at(-1).closed ? 1 : 0);
		this.closed = bars.slice(0, count);
		const priceChanged =
			!this.display || firstPrice < n || previous.length !== n;
		const offset = Math.max(
			0,
			bars.findIndex((bar) => bar.time >= from),
		);
		if (priceChanged || from !== this.display?.from_ms)
			this.sessions = this.sessionRanges(bars, offset, dirty);
		this.display = {
			timeframe: this.timeframe,
			from_ms: from,
			bars: bars.slice(offset),
			us_session_ranges: this.sessions,
		};
	}
	// A US cash session falls within one UTC date, including daylight-saving transitions.
	// Keep daily indices relative so clipping an earlier day only translates later ranges.
	sessionRanges(bars, offset, dirty) {
		const dayOf = (time) => Math.floor(time / 86_400_000);
		const changedDays = new Set(Array.from(dirty, dayOf));
		const next = new Map();
		const ranges = [];
		for (let i = offset; i < bars.length;) {
			const start = i;
			const day = dayOf(bars[i++].time);
			while (i < bars.length && dayOf(bars[i].time) === day) i++;
			const first = bars[start].time,
				last = bars[i - 1].time;
			let entry = this.sessionDays.get(day);
			if (
				changedDays.has(day) ||
				entry?.first !== first ||
				entry.last !== last
			) {
				entry = {
					first,
					last,
					ranges: calculateUsSessionRanges(bars.slice(start, i)),
				};
			}
			next.set(day, entry);
			for (const range of entry.ranges)
				ranges.push({
					...range,
					firstIndex: range.firstIndex + start - offset,
					lastIndex: range.lastIndex + start - offset,
				});
		}
		this.sessionDays = next;
		return ranges;
	}
}
