import { decodeChartBar, CHART_BAR_ENCODING } from '../../../../packages/market-features/wire.js';
import {
	DEFAULT_TIMEFRAME,
	TIMEFRAMES,
	FEATURE_STREAM_SCHEMA,
	CHART_HISTORY_MINUTES
} from '../../../../packages/market-features/contract.js';

/** Display state only. The server owns aggregation, indicators, corrections and retention. */
export class MarketDataStore {
	constructor() {
		this.timeframe = DEFAULT_TIMEFRAME;
		this.subscriptionId = 0;
		this.rows = new Map();
		this.revision = null;
		this.epoch = null;
		this.artifact = null;
		this.identity = null;
	}

	beginConnection() {
		this.subscriptionId++;
		this.revision = null;
		this.epoch = null;
		this.artifact = null;
	}

	get bars() {
		return [...this.rows.values()].sort((a, b) => a.time - b.time);
	}
	get subscription() {
		return {
			type: 'subscribe_features',
			timeframe: this.timeframe,
			subscription_id: this.subscriptionId,
			...(this.compactOverlays ? { compact_overlays: true } : {}),
			...(this.orderBookEnabled && this.orderBookSupported ? { orderbook: true } : {})
		};
	}

	setTimeframe(timeframe) {
		if (!Object.hasOwn(TIMEFRAMES, timeframe))
			throw new Error(`Unsupported timeframe: ${timeframe}`);
		this.timeframe = timeframe;
		this.beginConnection();
		this.rows.clear();
	}

	applyMessage(message) {
		if (!['feature_snapshot', 'feature_delta'].includes(message.type)) return null;
		if (message.subscription_id !== this.subscriptionId || message.timeframe !== this.timeframe)
			return null;
		if (
			message.feature_stream_schema !== FEATURE_STREAM_SCHEMA ||
			message.feature_schema_version !== 2 ||
			![
				CHART_BAR_ENCODING,
				'display-columns-v3',
				'display-columns-v2',
				'display-columns-v1'
			].includes(message.bar_encoding) ||
			!Number.isSafeInteger(message.revision) ||
			message.revision < 1 ||
			typeof message.publisher_epoch !== 'string' ||
			!message.publisher_epoch ||
			typeof message.feature_artifact_sha256 !== 'string' ||
			!message.feature_artifact_sha256
		)
			throw new Error('Invalid feature publication contract');
		if (
			this.epoch === message.publisher_epoch &&
			this.revision !== null &&
			message.revision <= this.revision
		)
			return null;
		if (
			message.type === 'feature_delta' &&
			(message.publisher_epoch !== this.epoch ||
				message.base_revision !== this.revision ||
				message.feature_artifact_sha256 !== this.artifact)
		)
			throw new Error('Feature revision gap; a new snapshot is required');
		const replacing = message.type === 'feature_snapshot';
		const reuseOverlays = message.overlays_unchanged === true;
		if (
			reuseOverlays &&
			(replacing || !this.compactOverlays || message.us_session_ranges !== undefined)
		)
			throw new Error('Invalid compact feature overlays');
		const usSessionRanges = reuseOverlays ? this.usSessionRanges : message.us_session_ranges;
		if (
			!Array.isArray(message.bars) ||
			message.bars.length > CHART_HISTORY_MINUTES ||
			!Array.isArray(usSessionRanges)
		)
			throw new Error('Invalid feature snapshot');
		const rows = replacing ? new Map() : this.rows;
		const removed = new Set(message.removed ?? []);
		const changes = message.bars.map((row) => decodeChartBar(row, message.bar_encoding));
		let size = rows.size;
		if (message.type === 'feature_delta') {
			if (
				!Array.isArray(message.removed) ||
				message.removed.some((time) => !Number.isSafeInteger(time))
			)
				throw new Error('Invalid feature removals');
			for (const time of removed) if (rows.has(time)) size--;
		}
		let previous = -Infinity;
		for (const bar of changes) {
			if (
				!Number.isSafeInteger(bar.time) ||
				bar.time % (TIMEFRAMES[this.timeframe] * 1000) !== 0 ||
				bar.time <= previous ||
				!['open', 'high', 'low', 'close', 'volume'].every((key) => Number.isFinite(bar[key])) ||
				bar.low <= 0 ||
				bar.volume < 0 ||
				bar.low > Math.min(bar.open, bar.close) ||
				bar.high < Math.max(bar.open, bar.close, bar.low) ||
				!Object.hasOwn(bar, 'rollingBands') ||
				!Object.hasOwn(bar, 'rollingCvd')
			)
				throw new Error('Invalid computed feature bar');
			previous = bar.time;
			if (removed.has(bar.time)) throw new Error('Conflicting feature patch');
			if (!rows.has(bar.time)) size++;
		}
		if (size > CHART_HISTORY_MINUTES) throw new Error('Feature retention exceeded');
		// Validate atomically before replacing anything the renderer can see.
		const index = (i) => Number.isInteger(i) && i >= 0 && i < size;
		if (
			(!reuseOverlays || size !== rows.size) &&
			usSessionRanges.some((r) => !index(r.firstIndex) || !index(r.lastIndex))
		)
			throw new Error('Feature overlay index is outside its snapshot');
		for (const time of removed) rows.delete(time);
		for (const bar of changes) rows.set(bar.time, bar);
		this.rows = rows;
		this.revision = message.revision;
		this.epoch = message.publisher_epoch;
		this.artifact = message.feature_artifact_sha256;
		this.identity = {
			throughSequence: message.through_sequence,
			journalHash: message.journal_hash,
			inputCutoff: message.input_cutoff_ms,
			publishedAt: message.published_at_ms,
			availableAt: message.durable_available_at_ms
		};
		const overlayKey = reuseOverlays ? this.overlayKey : JSON.stringify(usSessionRanges);
		this.usSessionRanges = usSessionRanges;
		const overlaysChanged = replacing || overlayKey !== this.overlayKey;
		this.overlayKey = overlayKey;
		return {
			overlaysChanged,
			kind: replacing ? 'replace' : 'patch',
			bars: replacing ? this.bars : changes,
			removed: [...removed],
			usSessionRanges
		};
	}
}
