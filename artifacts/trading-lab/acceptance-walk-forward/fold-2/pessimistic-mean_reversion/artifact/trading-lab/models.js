import { hash, freeze } from "./canonical.js";
export const MODEL_VERSION = "benchmark-models-v1";
export const MODEL_NAMES = [
	"flat",
	"passive",
	"trend",
	"mean_reversion",
	"price_only",
	"ensemble",
];
// Inputs are causal server features. No viewport normalization and no hindsight fitting.
export function vector(publication) {
	const f = publication?.decision?.features;
	if (
		!f ||
		!Number.isFinite(f.close) ||
		f.close <= 0 ||
		!Number.isFinite(f.open) ||
		f.open <= 0
	)
		throw new Error("Invalid model features");
	const priceReturn = Math.log(f.close / f.open);
	const vwap = f.rollingBands?.vwap;
	const distance =
		Number.isFinite(vwap) && vwap > 0 ? Math.log(f.close / vwap) : 0;
	const range = (f.high - f.low) / f.close;
	if (!Number.isFinite(range) || range < 0)
		throw new Error("Invalid price range");
	return [
		Math.max(-1, Math.min(1, priceReturn)),
		Math.max(-1, Math.min(1, distance)),
		Math.min(1, range),
	];
}
export function model(
	name,
	{ threshold = 0.0005, weights = [0, 1, 0, 0], training = null } = {},
) {
	if (
		!MODEL_NAMES.includes(name) ||
		!Number.isFinite(threshold) ||
		threshold < 0 ||
		weights.length !== 4 ||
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
	const artifact = freeze({
		schema_version: 1,
		version: MODEL_VERSION,
		name,
		threshold,
		weights: [...weights],
		training: structuredClone(training),
	});
	return {
		artifact,
		id: hash(artifact),
		predict(publication) {
			const x = vector(publication);
			const direction = (score) =>
				score > threshold ? 1 : score < -threshold ? -1 : 0;
			let score = 0,
				target = 0;
			if (name === "passive") target = 1;
			else if (name === "trend") {
				score = x[0];
				target = direction(score);
			} else if (name === "mean_reversion") {
				score = -x[1];
				target = direction(score);
			} else if (name === "price_only") {
				score =
					weights[0] + weights.slice(1).reduce((s, w, i) => s + w * x[i], 0);
				target = direction(score);
			} else if (name === "ensemble") {
				score = (x[0] - x[1]) / 2;
				target = direction(score);
			}
			return { target, score, reason: name, model_id: hash(artifact) };
		},
	};
}
// Deterministic ridge regression on bounded causal price features. Evaluation rows never enter fit.
export function fitRidge(rows, lambda = 0.01) {
	if (rows.length < 8 || !Number.isFinite(lambda) || lambda <= 0)
		throw new Error("Insufficient training data or invalid regularization");
	const n = 4,
		a = Array.from({ length: n }, () => Array(n + 1).fill(0));
	for (const row of rows) {
		if (
			!Array.isArray(row.x) ||
			row.x.length !== 3 ||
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
