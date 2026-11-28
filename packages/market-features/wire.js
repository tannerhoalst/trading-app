export const SUPPORTED_SCHEMA_VERSION = 19;

export function parseMarketMessage(raw) {
	let payload;
	try {
		payload =
			typeof raw === "string" ? JSON.parse(raw) : JSON.parse(String(raw));
	} catch (error) {
		throw new Error(`Invalid WebSocket JSON: ${error.message}`, {
			cause: error,
		});
	}
	if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
		throw new Error("WebSocket payload must be a JSON object");
	}
	if (typeof payload.type !== "string" || payload.type.length === 0) {
		throw new Error("WebSocket payload is missing its type discriminator");
	}
	if (
		payload.schema_version !== undefined &&
		payload.schema_version !== SUPPORTED_SCHEMA_VERSION
	) {
		throw new Error(`Unsupported WebSocket schema v${payload.schema_version}`);
	}
	return payload;
}

const PROFILE_SOURCES = new Set([
	"aggregate_btc_open_interest_and_oi_weighted_perp_price",
	"aggregate_base_open_interest_and_oi_weighted_perp_price",
]);

export function openInterestProfileMessageToState(payload) {
	if (payload?.type !== "open_interest_profile") return null;
	const acceptedCoverage = new Set([
		"locally_observed",
		"exchange_backfilled_and_live",
		"archive_sampled_and_locally_observed",
	]);
	if (
		!PROFILE_SOURCES.has(payload.source) ||
		!acceptedCoverage.has(payload.coverage)
	) {
		throw new Error(
			"Open interest profile must contain aggregate base-asset OI and OI-weighted perp prices",
		);
	}
	const binSize = Number(payload.bin_size);
	const valueAreaPct = Number(payload.value_area_pct);
	if (!Number.isFinite(binSize) || binSize <= 0) {
		throw new Error("Open interest profile bin_size must be positive");
	}
	if (
		!Number.isFinite(valueAreaPct) ||
		valueAreaPct <= 0 ||
		valueAreaPct > 100
	) {
		throw new Error(
			"Open interest profile value_area_pct must be between 0 and 100",
		);
	}
	if (!Array.isArray(payload.bins))
		throw new Error("Open interest profile bins must be an array");

	const bins = payload.bins
		.map((bin) => ({
			price: Number(bin?.price),
			openInterestAdded: Number(bin?.open_interest_added),
			openInterestRemoved: Number(bin?.open_interest_removed),
			netOpenInterest: Number(bin?.net_open_interest),
			openInterestActivity: Number(bin?.open_interest_activity),
			inValueArea: bin?.in_value_area === true,
		}))
		.filter(
			(bin) =>
				Number.isFinite(bin.price) &&
				bin.price > 0 &&
				Number.isFinite(bin.openInterestAdded) &&
				bin.openInterestAdded >= 0 &&
				Number.isFinite(bin.openInterestRemoved) &&
				bin.openInterestRemoved >= 0 &&
				Number.isFinite(bin.netOpenInterest) &&
				Number.isFinite(bin.openInterestActivity) &&
				bin.openInterestActivity > 0,
		)
		.sort((left, right) => left.price - right.price);

	return {
		sessionStart: Number(payload.session_start) || 0,
		observedFrom: Number(payload.observed_from) || null,
		observedTo: Number(payload.observed_to) || null,
		binSize,
		valueAreaPct,
		totalOpenInterestActivity:
			Number(payload.total_open_interest_activity) || 0,
		netOpenInterestChange: Number(payload.net_open_interest_change) || 0,
		pointOfControl: Number(payload.point_of_control) || null,
		valueAreaLow: Number(payload.value_area_low) || null,
		valueAreaHigh: Number(payload.value_area_high) || null,
		source: payload.source,
		coverage: payload.coverage,
		bins,
	};
}

// Versioned display projection. Full precision is preserved; research vectors retain all fields.
export const CHART_BAR_ENCODING = "display-columns-v4";
const BAND_FIELDS = [
	"vwap",
	"bandStd",
	"upperBand",
	"lowerBand",
	"innerUpperBand",
	"innerLowerBand",
	"windowCount",
	"sampleCount",
	"partial",
];
export function encodeChartBar(bar) {
	const oi = bar.openInterestOhlc;
	return [
		bar.time,
		bar.open,
		bar.high,
		bar.low,
		bar.close,
		bar.volume,
		bar.openInterest ?? null,
		oi ? [oi.open, oi.high, oi.low, oi.close, oi.coverage_complete] : null,
		bar.fundingRate ?? null,
		bar.fundingVenues ?? 0,
		bar.tradeCount ?? null,
		bar.rollingBands
			? BAND_FIELDS.map((key) => bar.rollingBands[key] ?? null)
			: null,
		bar.rollingCvd ? [bar.rollingCvd.score, bar.rollingCvd.partial] : null,
		bar.hurstExponent ?? null,
		bar.closed ?? null,
		bar.openInterestZScore ?? null,
	];
}
const COLUMN_COUNTS = {
	"display-columns-v1": 15,
	"display-columns-v2": 17,
	"display-columns-v3": 18,
	[CHART_BAR_ENCODING]: 16,
};
export function decodeChartBar(row, encoding = CHART_BAR_ENCODING) {
	const hurst = encoding === CHART_BAR_ENCODING ? 13 : 15;
	if (
		!Array.isArray(row) ||
		row.length !== COLUMN_COUNTS[encoding] ||
		(row.length > hurst && row[hurst] !== null && !Number.isFinite(row[hurst])) ||
		(row.length > hurst + 1 && row[hurst + 1] !== null && typeof row[hurst + 1] !== "boolean") ||
		(row.length > hurst + 2 && row[hurst + 2] !== null && !Number.isFinite(row[hurst + 2])) ||
		(row[7] !== null && (!Array.isArray(row[7]) || row[7].length !== 5)) ||
		(row[11] !== null &&
			(!Array.isArray(row[11]) || row[11].length !== BAND_FIELDS.length)) ||
		(row[12] !== null && (!Array.isArray(row[12]) || row[12].length !== 2))
	)
		throw new Error("Invalid display columns");
	return {
		time: row[0],
		openInterestZScore: row[hurst + 2] ?? null,
		hurstExponent: row[hurst] ?? null,
		closed: row[hurst + 1] ?? null,
		open: row[1],
		high: row[2],
		low: row[3],
		close: row[4],
		volume: row[5],
		openInterest: row[6],
		openInterestOhlc:
			row[7] === null
				? null
				: Object.fromEntries(
						["open", "high", "low", "close", "coverage_complete"].map(
							(key, i) => [key, row[7][i]],
						),
					),
		fundingRate: row[8],
		fundingVenues: row[9],
		tradeCount: row[10],
		rollingBands:
			row[11] === null
				? null
				: Object.fromEntries(BAND_FIELDS.map((key, i) => [key, row[11][i]])),
		rollingCvd:
			row[12] === null ? null : { score: row[12][0], partial: row[12][1] },
	};
}
