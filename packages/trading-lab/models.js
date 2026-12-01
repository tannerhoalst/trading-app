import { firstDecision } from "./schedule.js";
import { ELIGIBILITY_POLICY } from "../market-features/contract.js";
import {
	openInterestCandle,
	openInterestClose,
} from "../market-features/openInterest.js";
import { hash, freeze } from "./canonical.js";
export const ENTRY_RULE = "round-trip-spread-fees-impact-v1";
export const MODEL_VERSION = "benchmark-models-v2";
export const MODEL_NAMES = [
	"flat",
	"passive",
	"trend",
	"mean_reversion",
	"price_only",
	"ensemble",
];
// Column order and units are serialized with each fitted model and dataset.
const relativeColumnsV1 = [
	"close_open_log_return",
	"range_fraction",
	"close_vwap_zscore",
	"outer_band_width_fraction",
	"oi_zscore",
	"oi_change_pct",
	"perp_minus_spot_cvd_zscore",
	"spot_signed_volume_fraction",
	"perp_signed_volume_fraction",
	"perp_turnover_to_oi",
	"funding_fraction_8h",
	"hurst_exponent",
];

const relativeColumnsV2 = relativeColumnsV1.filter(
	(column) => column !== "perp_turnover_to_oi",
);
export const ARCHIVE_MODE = "provider_capture_simulation";
export const BOOK_PROFILE = "aggregate_relative_book";

export const featureSchemas = freeze({
	legacy: [
		"close_open_log_return",
		"close_vwap_log_distance",
		"range_fraction",
	],
	ohlc: ["close_open_log_return", "range_fraction"],
	aggregate: [
		"close_open_log_return",
		"close_vwap_log_distance",
		"range_fraction",
		"oi_base",
		"oi_change_base",
		"oi_zscore",
		"perp_minus_spot_cvd_zscore",
		"trades_per_bar",
		"funding_fraction_8h",
		"hurst_exponent",
	],
	aggregate_relative: relativeColumnsV1,
	aggregate_relative_v2: relativeColumnsV2,
	[BOOK_PROFILE]: [
		...relativeColumnsV2,
		"binance_perp_spread_bps",
		"binance_perp_normalized_ofi_30s",
	],
});

function signedVolumeFraction(delta, volume) {
	if (
		!Number.isFinite(delta) ||
		!Number.isFinite(volume) ||
		volume <= 0 ||
		Math.abs(delta) > volume
	)
		return null;
	return delta / volume;
}

function isRelativeProfile(profile) {
	return (
		profile === "aggregate_relative" ||
		profile === "aggregate_relative_v2" ||
		profile === BOOK_PROFILE
	);
}

function relativeVector(f, ret, range, includeTurnover) {
	const bands = f.rollingBands;
	const center = bands?.vwap;
	const fullBands =
		bands?.sampleCount === ELIGIBILITY_POLICY.warmup_bars &&
		bands.partial === false &&
		Number.isFinite(center) &&
		center > 0;
	const oi = openInterestCandle(f);
	const cvd = f.rollingCvd;
	const fullFlow = f.deltaComplete === true && f.deltaFinalized === true;
	const values = [
		ret,
		range,
		fullBands && Number.isFinite(bands.bandStd) && bands.bandStd > 0
			? (f.close - center) / bands.bandStd
			: null,
		fullBands &&
		Number.isFinite(bands.upperBand) &&
		Number.isFinite(bands.lowerBand) &&
		bands.upperBand >= bands.lowerBand
			? (bands.upperBand - bands.lowerBand) / center
			: null,
		openInterestClose(f) !== null &&
		f.openInterestSampleCount === ELIGIBILITY_POLICY.warmup_bars
			? f.openInterestZScore
			: null,
		oi ? 100 * ((oi.close - oi.open) / oi.open) : null,
		cvd?.sampleCount === ELIGIBILITY_POLICY.warmup_bars && cvd.partial === false
			? cvd.zScore
			: null,
		fullFlow ? signedVolumeFraction(f.spotDelta, f.spotVolume) : null,
		fullFlow ? signedVolumeFraction(f.perpDelta, f.perpVolume) : null,
	];
	if (includeTurnover) {
		values.push(
			fullFlow && oi && Number.isFinite(f.perpVolume) && f.perpVolume >= 0
				? f.perpVolume / f.close / oi.open
				: null,
		);
	}
	values.push(f.fundingRate, f.hurstExponent);
	return values.map((v) => (Number.isFinite(v) ? v : null));
}

const clip = (v) => Math.max(-1, Math.min(1, v));

function logVwapDistance(f) {
	const vwap = f.rollingBands?.vwap;
	return Number.isFinite(vwap) && vwap > 0
		? clip(Math.log(f.close / vwap))
		: null;
}

function bookInputs(publication) {
	const book = publication.decision_book,
		cutoff = publication.input_cutoff_ms;
	const archived = publication.availability_mode === ARCHIVE_MODE;
	const available = archived
		? book?.provider_received_at_ms
		: book?.durable_available_at_ms;
	const validSource = archived
		? book?.availability_mode === ARCHIVE_MODE &&
			/^[a-f0-9]{64}$/.test(book.source_sha256 ?? "")
		: book?.availability_mode === undefined &&
			Boolean(book?.capture_id) &&
			/^[a-f0-9]{64}$/.test(book?.receipt_sha256 ?? "");
	if (
		!book ||
		publication.timeframe !== "5m" ||
		book.symbol !== publication.symbol ||
		book.symbol !== "BTCUSDT" ||
		book.market !== "perpetual" ||
		book.venue !== "binance" ||
		!Number.isSafeInteger(cutoff) ||
		cutoff < 0 ||
		firstDecision(cutoff) !== cutoff ||
		book.as_of_ms !== cutoff ||
		!validSource ||
		![book.exchange_at_ms, book.input_received_ms, available].every(
			(t) =>
				Number.isSafeInteger(t) && t >= 0 && t <= cutoff && cutoff - t <= 2000,
		) ||
		book.input_received_ms > available
	)
		return [null, null];
	return [
		Number.isFinite(book.spread_bps) && book.spread_bps > 0
			? book.spread_bps
			: null,
		Number.isFinite(book.normalized_ofi_30s) ? book.normalized_ofi_30s : null,
	];
}

export function vector(publication, profile = "legacy") {
	const f = publication?.decision?.features;
	if (
		!f ||
		![f.open, f.high, f.low, f.close].every(
			(v) => Number.isFinite(v) && v > 0,
		) ||
		f.low > Math.min(f.open, f.close) ||
		f.high < Math.max(f.open, f.close)
	)
		throw new Error("Invalid model features");
	const ret = clip(Math.log(f.close / f.open)),
		range = clip((f.high - f.low) / f.close);
	if (isRelativeProfile(profile)) {
		const values = relativeVector(
			f,
			ret,
			range,
			profile === "aggregate_relative",
		);
		return profile === BOOK_PROFILE
			? values.concat(bookInputs(publication))
			: values;
	}
	if (profile === "ohlc") return [ret, range];
	const base = [ret, logVwapDistance(f), range];
	if (profile === "legacy") return base;
	if (profile !== "aggregate") throw new Error("Unknown feature profile");
	const oi = f.openInterestOhlc;
	return [
		...base,
		f.openInterest,
		oi?.coverage_complete ? oi.close - oi.open : null,
		f.openInterestSampleCount === 1440 ? f.openInterestZScore : null,
		f.rollingCvd?.zScore,
		f.tradeCount,
		f.fundingRate,
		f.hurstExponent,
	].map((v) => (Number.isFinite(v) ? v : null));
}

export function standardize(x, scaling) {
	return x.map((v, i) => (v - scaling.mean[i]) / scaling.scale[i]);
}

export function trainingScale(rows) {
	const n = rows[0].x.length,
		mean = Array(n).fill(0),
		m2 = Array(n).fill(0);
	for (const [i, { x }] of rows.entries())
		for (let j = 0; j < n; j++) {
			const diff = x[j] - mean[j];
			mean[j] += diff / (i + 1);
			m2[j] += diff * (x[j] - mean[j]);
		}
	return { mean, scale: m2.map((v) => Math.sqrt(v / rows.length) || 1) };
}
const treeNames = ["gbdt_linear", "gbdt_constant"];

function validateBooster(name, booster, dimension) {
	const validFeature = (i) => Number.isInteger(i) && i >= 0 && i < dimension;
	if (
		booster?.library !== "lightgbm" ||
		booster.version !== "4.6.0" ||
		booster.parameters?.linear_tree !== (name === "gbdt_linear") ||
		!Number.isSafeInteger(booster.parameters.min_data_in_leaf) ||
		booster.parameters.min_data_in_leaf < 1 ||
		!Number.isSafeInteger(booster.rounds) ||
		booster.rounds < 1 ||
		!Array.isArray(booster.trees) ||
		!booster.trees.length ||
		booster.trees.length > booster.rounds
	)
		throw new Error("Invalid boosted model");
	function check(node) {
		if (node && Object.hasOwn(node, "feature")) {
			if (!validFeature(node.feature) || !Number.isFinite(node.threshold))
				throw new Error("Invalid tree split");
			check(node.left);
			check(node.right);
		} else if (
			!Number.isSafeInteger(node?.count) ||
			node.count < booster.parameters.min_data_in_leaf ||
			!Number.isFinite(node.intercept) ||
			!Array.isArray(node.features) ||
			!Array.isArray(node.coefficients) ||
			node.features.length !== node.coefficients.length ||
			!node.features.every(validFeature) ||
			!node.coefficients.every(Number.isFinite) ||
			(name === "gbdt_constant" && node.features.length)
		)
			throw new Error("Invalid leaf evidence or coefficients");
	}
	booster.trees.forEach(check);
}
function treeScore(root, x) {
	let node = root;
	while (Object.hasOwn(node, "feature"))
		node = x[node.feature] <= node.threshold ? node.left : node.right;
	return node.features.reduce(
		(sum, feature, i) => sum + x[feature] * node.coefficients[i],
		node.intercept,
	);
}

export function model(
	name,
	{
		booster = null,
		threshold = 0.0005,
		training = null,
		entry_rule = training ? ENTRY_RULE : null,
		profile = "legacy",
		scaling = null,
		columns = featureSchemas[profile],
		weights = [0, 1, ...Array(Math.max(0, (columns?.length ?? 1) - 1)).fill(0)],
	} = {},
) {
	if (
		entry_rule !== (training ? ENTRY_RULE : null) ||
		(!MODEL_NAMES.includes(name) && !treeNames.includes(name)) ||
		!Number.isFinite(threshold) ||
		threshold < 0 ||
		!Object.hasOwn(featureSchemas, profile) ||
		JSON.stringify(columns) !== JSON.stringify(featureSchemas[profile]) ||
		(profile === "ohlc" && ["ensemble", "mean_reversion"].includes(name)) ||
		weights.length !== columns.length + 1 ||
		weights.some((x) => !Number.isFinite(x))
	)
		throw new Error("Invalid model artifact");
	if (
		training &&
		(!Number.isSafeInteger(training.through_ms) ||
			training.through_ms < 0 ||
			!/^[a-f0-9]{64}$/.test(training.dataset_sha256) ||
			!/^[a-f0-9]{64}$/.test(training.design_sha256))
	)
		throw new Error("Invalid training provenance");
	if (
		scaling &&
		(!Array.isArray(scaling.mean) ||
			!Array.isArray(scaling.scale) ||
			scaling.mean.length !== columns.length ||
			scaling.scale.length !== columns.length ||
			!scaling.mean.every(Number.isFinite) ||
			!scaling.scale.every((v) => Number.isFinite(v) && v > 0))
	)
		throw new Error("Invalid feature scaling");
	if (treeNames.includes(name)) {
		if (!scaling || !training)
			throw new Error("Missing fitted model provenance");
		validateBooster(name, booster, columns.length);
	} else if (booster !== null) throw new Error("Unexpected booster");
	const artifact = freeze({
		...(entry_rule && { entry_rule }),
		...(booster && { booster: structuredClone(booster) }),
		profile,
		columns: [...columns],
		scaling: structuredClone(scaling),
		schema_version: 1,
		version: MODEL_VERSION,
		name,
		threshold,
		...(!booster && { weights: [...weights] }),
		training: structuredClone(training),
	});
	const id = hash(artifact);
	return {
		artifact,
		id,
		predict(publication) {
			const raw = vector(publication, profile);
			if (raw.includes(null)) throw new Error("Missing model feature");
			const x = artifact.scaling ? standardize(raw, artifact.scaling) : raw;
			const direction = (score) =>
				score > threshold ? 1 : score < -threshold ? -1 : 0;
			let score = 0,
				target = 0;
			if (artifact.booster) {
				score = artifact.booster.trees.reduce(
					(sum, tree) => sum + treeScore(tree, x),
					0,
				);
				target = direction(score);
			} else if (name === "passive") target = 1;
			else if (name === "trend") {
				score = x[0];
				target = direction(score);
			} else if (name === "mean_reversion") {
				score = -(isRelativeProfile(profile)
					? logVwapDistance(publication.decision.features)
					: x[1]);
				target = direction(score);
			} else if (name === "price_only") {
				score =
					artifact.weights[0] +
					artifact.weights.slice(1).reduce((s, w, i) => s + w * x[i], 0);
				target = direction(score);
			} else if (name === "ensemble") {
				const distance = isRelativeProfile(profile)
					? logVwapDistance(publication.decision.features)
					: x[1];
				score = (x[0] - distance) / 2;
				target = direction(score);
			}
			return { target, score, reason: name, model_id: id };
		},
	};
}
// Deterministic ridge regression on the supplied causal features. Evaluation rows never enter fit.
export function fitRidge(rows, lambda = 0.01) {
	if (rows.length < 8 || !Number.isFinite(lambda) || lambda <= 0)
		throw new Error("Insufficient training data or invalid regularization");
	const n = rows[0].x.length + 1,
		a = Array.from({ length: n }, () => Array(n + 1).fill(0));
	for (const row of rows) {
		if (
			!Array.isArray(row.x) ||
			row.x.length !== n - 1 ||
			[...row.x, row.y].some((x) => !Number.isFinite(x))
		)
			throw new Error("Invalid training row");
		const x = [1, ...row.x];
		for (let i = 0; i < n; i++) {
			for (let j = 0; j < n; j++) a[i][j] += x[i] * x[j];
			a[i][n] += x[i] * row.y;
		}
	}
	for (let i = 1; i < n; i++) a[i][i] += lambda * rows.length;
	for (let i = 0; i < n; i++) {
		let pivot = i;
		for (let j = i + 1; j < n; j++)
			if (Math.abs(a[j][i]) > Math.abs(a[pivot][i])) pivot = j;
		[a[i], a[pivot]] = [a[pivot], a[i]];
		if (Math.abs(a[i][i]) < 1e-14) throw new Error("Singular training design");
		const v = a[i][i];
		for (let j = i; j <= n; j++) a[i][j] /= v;
		for (let k = 0; k < n; k++)
			if (k !== i) {
				const f = a[k][i];
				for (let j = i; j <= n; j++) a[k][j] -= f * a[i][j];
			}
	}
	return a.map((row) => row[n]);
}
