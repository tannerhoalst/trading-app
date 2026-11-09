import fs from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";
import { createHash } from "node:crypto";
import {
	FeatureEngine,
	decisionVector,
	FEATURE_FILES,
} from "../market-features/index.js";
import { WINDOW_POLICY } from "../market-features/contract.js";
import { canonical, hash } from "./canonical.js";
import { price, qty, format, ceilDiv, BPS, integer } from "./fixed.js";
export function featureHash() {
	return createHash("sha256")
		.update(
			Buffer.concat(
				FEATURE_FILES.map((name) =>
					fs.readFileSync(
						new URL("../market-features/" + name, import.meta.url),
					),
				),
			),
		)
		.digest("hex");
}
export async function fileHash(file) {
	const h = createHash("sha256");
	for await (const bytes of fs.createReadStream(file)) h.update(bytes);
	return h.digest("hex");
}
export async function* lines(file) {
	const stream = fs.createReadStream(file);
	try {
		for await (const line of createInterface({
			input: stream,
			crlfDelay: Infinity,
		})) {
			if (Buffer.byteLength(line) > 64 * 1024 * 1024)
				throw new Error("Oversized input record");
			if (!line) throw new Error("Empty input record");
			yield JSON.parse(line);
		}
	} finally {
		stream.destroy();
	}
}
export async function verifyTape(directory) {
	const manifest = JSON.parse(
		fs.readFileSync(path.join(directory, "manifest.json"), "utf8"),
	);
	if (
		manifest.schema_version !== 1 ||
		manifest.feature_artifact_sha256 !== featureHash()
	)
		throw new Error("Tape feature contract mismatch");
	if (
		(await fileHash(path.join(directory, "tape.jsonl"))) !==
		manifest.tape_sha256
	)
		throw new Error("Tape checksum mismatch");
	return manifest;
}
export async function writeTape(directory, events, metadata) {
	fs.mkdirSync(directory);
	const file = fs.openSync(path.join(directory, "tape.jsonl"), "wx"),
		h = createHash("sha256");
	let count = 0,
		last = -1;
	try {
		for await (const e of events) {
			integer(e.available_at_ms, "tape availability");
			if (e.available_at_ms < last) throw new Error("Tape availability order");
			last = e.available_at_ms;
			const bytes = Buffer.from(canonical(e) + "\n");
			let offset = 0;
			while (offset < bytes.length) offset += fs.writeSync(file, bytes, offset);
			h.update(bytes);
			count++;
		}
		fs.fsyncSync(file);
	} finally {
		fs.closeSync(file);
	}
	const manifest = {
		schema_version: 1,
		feature_artifact_sha256: featureHash(),
		...metadata,
		events: count,
		tape_sha256: h.digest("hex"),
	};
	const fd = fs.openSync(path.join(directory, "manifest.json"), "wx");
	try {
		fs.writeFileSync(fd, canonical(manifest) + "\n");
		fs.fsyncSync(fd);
	} finally {
		fs.closeSync(fd);
	}
	const dir = fs.openSync(directory, "r");
	fs.fsyncSync(dir);
	fs.closeSync(dir);
	return manifest;
}
export async function compileBundle(bundle, output, config, options = {}) {
	const settings = {
		interval_ms: 300000,
		offset_ms: 121000,
		compute_latency_ms: 100,
		proxy_spread_bps: 4,
		funding_interval_ms: 28800000,
		...options,
	};
	integer(settings.interval_ms, "decision interval", 60000, 86400000);
	integer(settings.offset_ms, "decision offset", 0, settings.interval_ms - 1);
	integer(settings.compute_latency_ms, "compute latency", 1, 60000);
	integer(settings.proxy_spread_bps, "proxy spread", 1, 1000);
	integer(settings.funding_interval_ms, "funding interval", 3600000, 86400000);
	const manifest = JSON.parse(
		fs.readFileSync(path.join(bundle, "manifest.json"), "utf8"),
	);
	if (
		manifest.schema_version !== 1 ||
		manifest.symbol !== config.symbol ||
		manifest.feature_artifact_sha256 !== featureHash()
	)
		throw new Error("Incompatible replay bundle");
	for (const name of ["seed.json", "minutes.jsonl", "events.jsonl"])
		if (
			(await fileHash(path.join(bundle, name))) !== manifest.files[name].sha256
		)
			throw new Error("Corrupt replay bundle: " + name);
	const seed = JSON.parse(
		fs.readFileSync(path.join(bundle, "seed.json"), "utf8"),
	);
	const engine = new FeatureEngine(seed),
		timeframe = settings.interval_ms === 900000 ? "15m" : "5m";
	if (![300000, 900000].includes(settings.interval_ms))
		throw new Error("Only 5m and 15m research schedules supported");
	async function* events() {
		const streams = [
			lines(path.join(bundle, "events.jsonl"))[Symbol.asyncIterator](),
			lines(path.join(bundle, "minutes.jsonl"))[Symbol.asyncIterator](),
		];
		const heads = await Promise.all(streams.map((s) => s.next()));
		let tick =
			Math.ceil(
				(manifest.from_ms - settings.offset_ms) / settings.interval_ms,
			) *
				settings.interval_ms +
			settings.offset_ms;
		let funding =
			(Math.floor(manifest.from_ms / settings.funding_interval_ms) + 1) *
			settings.funding_interval_ms;
		let pending = null,
			lastExchange = 0,
			lastTradeId = -1n,
			mark = null,
			rate = null,
			rateAt = 0;
		try {
			while (true) {
				const times = heads.map((h) =>
					h.done ? Infinity : h.value.durable_at_ms,
				);
				const next = Math.min(
					...times,
					tick,
					funding,
					pending?.available_at_ms ?? Infinity,
				);
				if (next > manifest.to_ms) break;
				if (!Number.isSafeInteger(next))
					throw new Error("Missing durable boundary");
				// Consume journals before the clock at a shared timestamp: every committed input is known.
				const index = times.indexOf(next);
				if (index >= 0) {
					const r = heads[index].value;
					heads[index] = await streams[index].next();
					if (index === 1) {
						engine.apply(r);
						continue;
					}
					const event = r.event;
					if (event.kind === "funding" && event.venue === "binance") {
						rate = event.rate_8h;
						rateAt = next;
					}
					if (event.kind !== "trade") continue;
					const t = event.trade;
					if (
						t.venue !== "binance" ||
						t.market !== "Perpetual" ||
						!t.id ||
						!/^\d+$/.test(t.id)
					)
						continue;
					const id = BigInt(t.id);
					if (
						id <= lastTradeId ||
						t.timestamp_ms < lastExchange ||
						t.timestamp_ms > next
					)
						continue;
					lastTradeId = id;
					lastExchange = t.timestamp_ms;
					const mid = price(t.price.toFixed(6)),
						step = qty(config.quantity_step),
						tickSize = price(config.price_tick);
					const size = (qty(t.quantity_base.toFixed(8)) / 2n / step) * step;
					const half = ceilDiv(
						mid * BigInt(settings.proxy_spread_bps),
						2n * BPS,
					);
					const bid = ((mid - half) / tickSize) * tickSize,
						ask = ceilDiv(mid + half, tickSize) * tickSize;
					if (bid <= 0n || !size) continue;
					mark = format(mid);
					yield {
						id: `trade:${t.id}`,
						type: "market",
						symbol: config.symbol,
						venue: config.venue,
						available_at_ms: next,
						exchange_at_ms: t.timestamp_ms,
						bids: [[format(bid), format(size, 8)]],
						asks: [[format(ask), format(size, 8)]],
						source_sequence: r.sequence,
						liquidity: "trade_proxy",
					};
				} else if (next === funding) {
					if (
						mark !== null &&
						Number.isFinite(rate) &&
						funding - rateAt <= 120000 &&
						funding - lastExchange <= config.risk.max_market_age_ms
					)
						yield {
							id: `funding-estimate:${funding}`,
							type: "funding",
							available_at_ms: funding,
							effective_at_ms: funding,
							mark_price: mark,
							rate: rate.toFixed(8),
							estimated: true,
						};
					else
						yield {
							id: `missing-funding:${funding}`,
							type: "control",
							action: "halt_entries",
							reason: "funding_estimate_unavailable",
							available_at_ms: funding,
						};
					funding += settings.funding_interval_ms;
				} else if (pending && next === pending.available_at_ms) {
					yield pending;
					pending = null;
				} else {
					const decision = decisionVector(engine.decision(tick, timeframe));
					const publication = {
						schema_version: 2,
						feature_schema_version: 2,
						symbol: config.symbol,
						timeframe,
						feature_artifact_sha256: featureHash(),
						through_sequence: decision.through_sequence,
						journal_hash: decision.journal_hash,
						durable_available_at_ms: decision.durable_available_at_ms,
						input_cutoff_ms: tick,
						feature_ready_at_ms: tick + settings.compute_latency_ms,
						published_at_ms: tick + settings.compute_latency_ms,
						served_at_ms: tick + settings.compute_latency_ms,
						decision_time_ms: null,
						eligibility: decision.eligibility,
						window_policy: WINDOW_POLICY,
						decision,
					};
					pending = {
						id: `feature:${tick}`,
						type: "feature",
						available_at_ms: publication.published_at_ms,
						publication,
					};
					tick += settings.interval_ms;
				}
			}
			yield { id: "end", type: "clock", available_at_ms: manifest.to_ms };
		} finally {
			await Promise.all(streams.map((s) => s.return()));
		}
	}
	return writeTape(output, events(), {
		source_bundle_sha256: hash(manifest),
		source_manifest: manifest,
		settings,
		execution_model: "trade-proxy-taker-v1",
		funding_model: "last-observed-estimate; not realized exchange settlements",
		promotion_eligible: false,
	});
}
