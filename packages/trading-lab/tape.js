import { decisionSchedule, firstDecision } from "./schedule.js";
import fs from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";
import { createHash } from "node:crypto";
import { FeatureEngine, FEATURE_FILES } from "../market-features/index.js";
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
function recordingBounds(manifests) {
	if (
		!manifests.every((m) =>
			Object.hasOwn(m.files["minutes.jsonl"], "start_cursor"),
		)
	)
		return undefined;
	const recordingSpans = [];
	for (const m of manifests) {
		const feeds = Object.entries(m.files)
			.filter(([name]) => name !== "seed.json")
			.map(([, f]) => f);
		if (
			!feeds.every(
				(f) =>
					Number.isSafeInteger(f.observed_from_ms) &&
					Number.isSafeInteger(f.observed_to_ms),
			)
		)
			continue;
		const from_ms = Math.max(
				m.from_ms,
				...feeds.map((f) => f.observed_from_ms),
			),
			to_ms = Math.min(m.to_ms, ...feeds.map((f) => f.observed_to_ms));
		if (to_ms <= from_ms) continue;
		if (recordingSpans.at(-1)?.to_ms === from_ms)
			recordingSpans.at(-1).to_ms = to_ms;
		else recordingSpans.push({ from_ms, to_ms });
	}
	return recordingSpans;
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
	if (manifest.source_manifest) {
		if (hash(manifest.source_manifest) !== manifest.source_bundle_sha256)
			throw new Error("Tape source manifest checksum mismatch");
		const expected = recordingBounds(
			manifest.source_manifest.recordings ?? [manifest.source_manifest],
		);
		if (
			canonical(expected ?? null) !==
			canonical(manifest.recording_spans ?? null)
		)
			throw new Error("Tape recording bounds mismatch");
	}
	return manifest;
}
export async function writeTape(directory, events, metadata) {
	fs.mkdirSync(directory);
	const file = fs.openSync(path.join(directory, "tape.jsonl"), "wx"),
		h = createHash("sha256");
	let count = 0,
		last = -1,
		firstQuote = null,
		lastQuote = null;
	try {
		for await (const e of events) {
			integer(e.available_at_ms, "tape availability");
			if (e.available_at_ms < last) throw new Error("Tape availability order");
			last = e.available_at_ms;
			if (e.type === "market") {
				firstQuote ??= last;
				lastQuote = last;
			}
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
		...(firstQuote !== null && {
			observed_quote_span: { from_ms: firstQuote, to_ms: lastQuote },
		}),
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
// Raw streams are joined before the decision clock runs. A publication, order-book
// gap or funding observation can straddle an export boundary.
async function loadRecordings(paths, config) {
	const parts = [];
	for (const dir of paths) {
		const manifest = JSON.parse(
			fs.readFileSync(path.join(dir, "manifest.json"), "utf8"),
		);
		if (
			manifest.schema_version !== 1 ||
			manifest.symbol !== config.symbol ||
			manifest.feature_artifact_sha256 !== featureHash() ||
			!Number.isSafeInteger(manifest.from_ms) ||
			!Number.isSafeInteger(manifest.to_ms) ||
			manifest.to_ms <= manifest.from_ms
		)
			throw new Error("Incompatible replay bundle");
		const feeds = ["minutes.jsonl", "events.jsonl"];
		if (manifest.files["book.jsonl"]) feeds.push("book.jsonl");
		for (const file of ["seed.json", ...feeds])
			if (
				(await fileHash(path.join(dir, file))) !== manifest.files[file].sha256
			)
				throw new Error("Corrupt replay bundle: " + file);
		const prior = parts.at(-1)?.manifest;
		if (prior) {
			if (
				prior.to_ms !== manifest.from_ms ||
				Boolean(prior.files["book.jsonl"]) !== feeds.includes("book.jsonl")
			)
				throw new Error("Recording gap, overlap or execution source change");
			for (const feed of feeds) {
				const left = prior.files[feed],
					right = manifest.files[feed];
				if (
					left.end_cursor == null ||
					right.start_cursor == null ||
					canonical(left.end_cursor) !== canonical(right.start_cursor) ||
					(feed === "book.jsonl" &&
						left.projection_sha256 !== right.projection_sha256)
				)
					throw new Error(
						"Recording cursor mismatch or missing evidence: " + feed,
					);
			}
		}
		const seed = JSON.parse(
			fs.readFileSync(path.join(dir, "seed.json"), "utf8"),
		);
		if (
			manifest.files["minutes.jsonl"].start_cursor &&
			canonical([seed.through_sequence, seed.journal_hash]) !==
				canonical(manifest.files["minutes.jsonl"].start_cursor)
		)
			throw new Error("Minute seed does not match recording cursor");
		parts.push({ dir, manifest, ...(!parts.length && { seed }) });
	}
	return parts;
}
async function* recordingStream(parts, name) {
	for (const [i, { dir, manifest }] of parts.entries()) {
		for await (const event of lines(path.join(dir, name))) {
			// Raw journals are (from,to]. Book projections include both endpoints.
			if (
				i &&
				name === "book.jsonl" &&
				event.available_at_ms === manifest.from_ms
			)
				continue;
			yield event;
		}
	}
}
export async function compileBundle(bundle, output, config, options = {}) {
	const settings = {
		...decisionSchedule,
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
	const parts = await loadRecordings(
		Array.isArray(bundle) ? bundle : [bundle],
		config,
	);
	if (!parts.length) throw new Error("No recordings");
	const first = parts[0].manifest;
	const manifest =
		parts.length === 1
			? first
			: {
					symbol: first.symbol,
					from_ms: first.from_ms,
					to_ms: parts.at(-1).manifest.to_ms,
					recordings: parts.map((part) => part.manifest),
				};
	const observedBook = Boolean(first.files["book.jsonl"]);
	const seed = parts[0].seed;
	const artifactHash = featureHash();
	const engine = new FeatureEngine(seed),
		timeframe = settings.interval_ms === 900000 ? "15m" : "5m";
	if (![300000, 900000].includes(settings.interval_ms))
		throw new Error("Only 5m and 15m research schedules supported");
	async function* events() {
		const streams = [
			recordingStream(parts, "events.jsonl")[Symbol.asyncIterator](),
			recordingStream(parts, "minutes.jsonl")[Symbol.asyncIterator](),
		];
		if (observedBook)
			streams.push(
				recordingStream(parts, "book.jsonl")[Symbol.asyncIterator](),
			);
		const heads = await Promise.all(streams.map((s) => s.next()));
		let tick = firstDecision(manifest.from_ms, settings);
		let funding =
			(Math.floor(manifest.from_ms / settings.funding_interval_ms) + 1) *
			settings.funding_interval_ms;
		let decisionBook = null;
		let pending = null,
			lastExchange = 0,
			lastTradeId = -1n,
			mark = null,
			rate = null,
			rateAt = 0;
		try {
			while (true) {
				const times = heads.map((h) =>
					h.done
						? Infinity
						: (h.value.durable_at_ms ?? h.value.available_at_ms),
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
					if (index === 2) {
						if (r.type === "book_features") {
							if (r.available_at_ms !== r.decision_book?.as_of_ms)
								throw new Error("Book features do not match recording time");
							decisionBook = r.decision_book;
							continue;
						}
						if (r.type === "market") {
							mark = format((price(r.bids[0][0]) + price(r.asks[0][0])) / 2n);
							lastExchange = r.exchange_at_ms;
						} else if (r.type === "disconnect") {
							decisionBook = null;
							mark = null;
						} else throw new Error("Invalid recorded book event");
						yield r;
						continue;
					}
					if (index === 1) {
						engine.apply(r);
						continue;
					}
					const event = r.event;
					if (event.kind === "funding" && event.venue === "binance") {
						rate = event.rate_8h;
						rateAt = next;
					}
					if (observedBook || event.kind !== "trade") continue;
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
					const decision = engine.compactDecision(tick, timeframe);
					const publication = {
						...(decisionBook?.as_of_ms === tick && {
							decision_book: decisionBook,
						}),
						schema_version: 2,
						feature_schema_version: 2,
						symbol: config.symbol,
						timeframe,
						feature_artifact_sha256: artifactHash,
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
	const bounds = recordingBounds(parts.map((p) => p.manifest));
	return writeTape(output, events(), {
		source_bundle_sha256: hash(manifest),
		source_manifest: manifest,
		...(bounds !== undefined && { recording_spans: bounds }),
		settings,
		execution_model: observedBook
			? "recorded-binance-bbo-v1"
			: "trade-proxy-taker-v1",
		funding_model: "last-observed-estimate; not realized exchange settlements",
		promotion_eligible: false,
	});
}
