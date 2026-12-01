// Offline BTC training. Keep the full depth stream on disk for one UTC hour at a time.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { spawn } from "node:child_process";
import { buildFeatureBars, storedRowToBar } from "../market-features/index.js";
import { rollingDistribution } from "../market-features/rollingDistribution.js";
import { openInterestClose } from "../market-features/openInterest.js";
import {
	FULL_TRADE_MASK,
	FULL_VENUE_MASK,
} from "../market-features/contract.js";
import {
	ARCHIVE_MODE,
	BOOK_PROFILE,
	featureSchemas,
	vector,
} from "./models.js";
import { codeHash } from "./runtime.js";
import { featureHash, fileHash, lines } from "./tape.js";
import { canonical, hash } from "./canonical.js";
import { evaluateRows, evaluationDesign, labelCollector } from "./evaluate.js";
import { archiveEligibility } from "./historicalEligibility.js";
import { RecordingCoverage, DecisionCoverage } from "./coverage.js";
import { decisionSchedule, firstDecision } from "./schedule.js";

const HOUR = 3600000,
	DAY = HOUR * 24,
	BAR = decisionSchedule.interval_ms;
const root = fileURLToPath(new URL("../../", import.meta.url));
const backend = path.join(root, "target/release/backend");
const save = (file, value) =>
	fs.writeFileSync(file, canonical(value) + "\n", { flag: "wx" });
function hourTime(value) {
	const at = /^\d+$/.test(value) ? Number(value) : Date.parse(value);
	if (
		!Number.isSafeInteger(at) ||
		at < 6 * DAY ||
		at % HOUR ||
		(!/^\d+$/.test(value) && !value.endsWith("Z"))
	)
		throw new Error(
			"Specify a UTC hour as ISO-8601 with Z or epoch milliseconds",
		);
	return at;
}
function run(command, args) {
	return new Promise((resolve, reject) => {
		const child = spawn(command, args.map(String), {
			cwd: root,
			stdio: ["ignore", 2, 2],
		});
		child.on("error", reject);
		child.on("close", (code) =>
			code === 0
				? resolve()
				: reject(new Error(path.basename(command) + " exited with " + code)),
		);
	});
}

export function archiveMinute({ row, price_source, missing_trade_sources }) {
	const minute = storedRowToBar(row);
	minute.priceVerified =
		price_source === "binance_rest" &&
		row.provenance?.candle === "futures_kline";
	const oi = row.open_interest_ohlc;
	minute.archiveClosingOI =
		oi?.venue_mask === FULL_VENUE_MASK &&
		oi.close === row.open_interest &&
		row.provenance?.open_interest === "historical_archive" &&
		Number.isFinite(oi.close) &&
		oi.close > 0
			? oi.close
			: null;
	const delta = row.trade_delta;
	// In-memory archive policy only. Raw summaries and live feed health keep their provenance.
	minute.deltaComplete =
		Array.isArray(missing_trade_sources) &&
		!missing_trade_sources.length &&
		delta?.universe_mask === FULL_TRADE_MASK &&
		delta.coverage_mask === FULL_TRADE_MASK &&
		delta.finalized === true &&
		Number.isFinite(minute.perpDelta) &&
		Number.isFinite(minute.spotDelta);
	return minute;
}

// A fresh five-venue close remains an OI z-score observation even when the
// opening level of that minute was unavailable for the percentage change.
export function archiveBars(minutes, end) {
	const { bars } = buildFeatureBars(minutes, "5m", end);
	const closing = new Map(
		minutes
			.filter((m) => m.time % BAR === BAR - 60000)
			.map((m) => [m.time + 60000 - BAR, m.archiveClosingOI]),
	);
	if (
		bars.some((b) => (closing.get(b.time) ?? null) !== openInterestClose(b))
	) {
		const observe = rollingDistribution(1440);
		for (const b of bars) {
			const level = closing.get(b.time) ?? null;
			const stats = observe(level);
			if (level !== null && openInterestClose(b) === null) {
				b.openInterest = level;
				b.openInterestOhlc = { close: level, coverage_complete: false };
			}
			b.openInterestZScore = stats.zScore;
			b.openInterestSampleCount = stats.sampleCount;
		}
	}
	for (const b of bars) delete b.archiveClosingOI;
	return bars;
}

// Daily batches reuse five days of minute context. Every rolling calculation is trailing.
async function* featureDays(file, from, to) {
	const iterator = lines(file)[Symbol.asyncIterator]();
	let head = await iterator.next(),
		minutes = [];
	try {
		for (let start = from; start < to;) {
			const end = Math.min(to, Math.floor(start / DAY) * DAY + DAY);
			minutes = minutes.filter((m) => m.time >= start - 5 * DAY - BAR);
			while (!head.done && head.value.row.candle_open_time * 1000 < end) {
				minutes.push(archiveMinute(head.value));
				head = await iterator.next();
			}
			const bars = archiveBars(minutes, end);
			const byTime = new Map();
			let contiguous = 0,
				previous = null;
			for (const bar of bars) {
				contiguous =
					bar.coverage.priceComplete && bar.priceVerified
						? previous === bar.time - BAR
							? contiguous + 1
							: 1
						: 0;
				byTime.set(bar.time, { bar, contiguous });
				previous = bar.time;
			}
			yield { start, end, byTime };
			start = end;
		}
	} finally {
		await iterator.return();
	}
}

export async function exportArchive(
	{ from, to, output, cache, books, offline },
	config,
) {
	from = hourTime(from);
	to = hourTime(to);
	if (to <= from || to > Date.now())
		throw new Error("Expected a completed historical interval");
	output = path.resolve(output);
	cache = path.resolve(cache);
	books = path.resolve(books ?? path.join(cache, "books"));
	fs.mkdirSync(output);
	fs.mkdirSync(books, { recursive: true });
	const scratch = fs.mkdtempSync(path.join(output, ".building-"));
	try {
		const minutePath = path.join(scratch, "minutes.jsonl");
		const reader = path.join(scratch, "archive-reader");
		fs.copyFileSync(backend, reader, fs.constants.COPYFILE_EXCL);
		const backendHash = await fileHash(reader);
		const studyHash = codeHash();
		const warmup = from - 5 * DAY - HOUR;
		await run(reader, [
			"study-minutes",
			warmup,
			to,
			scratch,
			path.join(cache, "summaries"),
			offline ? "offline" : "fetch",
		]);
		const minutesHash = await fileHash(minutePath);
		const coverage = new DecisionCoverage(),
			recording = new RecordingCoverage(BAR);
		const columns = featureSchemas[BOOK_PROFILE],
			available = Object.fromEntries(columns.map((c) => [c, 0]));
		const decisions = fs.openSync(path.join(scratch, "decisions.jsonl"), "wx");
		const bookSources = [];
		const collector = labelCollector(
			{
				...config,
				...config.risk,
				feature_profile: BOOK_PROFILE,
				archive: true,
				retain_rows: false,
			},
			(row) => {
				coverage.record(row);
				for (const [i, v] of (row.x ?? []).entries())
					if (Number.isFinite(v)) available[columns[i]]++;
				fs.writeFileSync(decisions, canonical(row) + "\n");
			},
		);
		const artifact = featureHash();
		let slot = firstDecision(from),
			book = null;
		// Match the existing replay's modeled 100 ms feature publication latency.
		function publish(byTime) {
			const closed = byTime.get(slot - decisionSchedule.offset_ms - BAR);
			const published = slot + 100;
			const publication = {
				schema_version: 2,
				feature_schema_version: 2,
				symbol: "BTCUSDT",
				timeframe: "5m",
				feature_artifact_sha256: artifact,
				availability_mode: ARCHIVE_MODE,
				archive_minutes_sha256: minutesHash,
				archive_contiguous_bars: closed?.contiguous ?? 0,
				through_sequence: Math.floor(slot / BAR),
				journal_hash: null,
				input_cutoff_ms: slot,
				published_at_ms: published,
				decision_book: book?.as_of_ms === slot ? book : null,
				decision: { features: closed?.bar ?? null },
			};
			collector.consume({
				type: "feature",
				available_at_ms: published,
				publication,
			});
			slot += BAR;
		}
		async function replayHour(hour, byTime) {
			const name = new Date(hour).toISOString().slice(0, 13);
			const parquet = path.join(books, name + "-BTCUSDT.parquet");
			const events = path.join(scratch, "hour.jsonl"),
				meta = path.join(scratch, "book.json");
			let unavailable = null;
			if (!fs.existsSync(parquet) && !offline) {
				try {
					await run("python3", [
						path.join(root, "scripts/orderbook_download.py"),
						books,
						name,
					]);
				} catch (e) {
					unavailable = e.message;
				}
			}
			if (!fs.existsSync(parquet)) {
				bookSources.push({
					hour_ms: hour,
					missing: true,
					error: unavailable ?? "absent from cache",
				});
				collector.consume({ type: "disconnect", available_at_ms: hour });
			} else {
				await run(reader, [
					"orderbook",
					"study-hour",
					hour,
					parquet,
					events,
					meta,
					path.join(scratch, "book-state.json"),
				]);
				const source = JSON.parse(fs.readFileSync(meta));
				bookSources.push(source);
				for await (const e of lines(events)) {
					if (e.available_at_ms >= to + BAR + 2 * config.order_ttl_ms) break;
					while (slot < to && slot + 100 < e.available_at_ms) publish(byTime);
					if (e.type === "book_features") book = e.decision_book;
					else {
						if (e.type === "market") recording.observe(e);
						collector.consume(e);
					}
				}
				fs.unlinkSync(events);
				fs.unlinkSync(meta);
			}
			while (slot < Math.min(to, hour + HOUR)) publish(byTime);
		}
		try {
			await replayHour(from - HOUR, new Map()); // Establish the recording boundary and native book sequence.
			for await (const { start, end, byTime } of featureDays(
				minutePath,
				from,
				to,
			))
				for (let hour = start; hour < end; hour += HOUR)
					await replayHour(hour, byTime);
			await replayHour(to, new Map()); // Tail quotes can complete the last five-minute label.
			collector.finish();
			fs.fsyncSync(decisions);
		} finally {
			fs.closeSync(decisions);
		}
		const missingTradeMinutes = {};
		for await (const source of lines(
			path.join(scratch, "minute-sources.jsonl"),
		)) {
			if (source.hour_ms >= warmup && source.trade_gap_minutes > 0)
				missingTradeMinutes[source.exchange] =
					(missingTradeMinutes[source.exchange] ?? 0) +
					source.trade_gap_minutes;
		}
		const manifest = {
			missing_trade_minutes_including_warmup: missingTradeMinutes,
			backend_sha256: backendHash,
			study_engine_sha256: studyHash,
			candle_clock:
				"closed archive minutes assumed available by scheduled cutoff",
			book_clock: "provider receipt, rounded up to milliseconds",
			publication_latency_ms: 100,
			schema_version: 1,
			availability_mode: ARCHIVE_MODE,
			profile: BOOK_PROFILE,
			columns,
			from_ms: from,
			to_ms: to,
			feature_artifact_sha256: artifact,
			warmup_from_ms: warmup,
			minutes_sha256: minutesHash,
			minute_sources_sha256: await fileHash(
				path.join(scratch, "minute-sources.jsonl"),
			),
			decisions_sha256: await fileHash(path.join(scratch, "decisions.jsonl")),
			book_sources: bookSources,
			recording_spans: recording.spans([
				{
					from_ms: Math.max(from, recording.first),
					to_ms: Math.min(to, recording.last),
				},
			]),
			settings: decisionSchedule,
			label_config: config,
			coverage: coverage.count(from, to),
			input_available_decisions: available,
			daily: coverage.daily(from, to),
			promotion_eligible: false,
		};
		for (const file of ["decisions.jsonl", "minute-sources.jsonl"])
			fs.renameSync(path.join(scratch, file), path.join(output, file));
		save(path.join(output, "manifest.json"), manifest);
		return {
			output,
			profile: BOOK_PROFILE,
			coverage: manifest.coverage,
			input_available_decisions: available,
		};
	} finally {
		fs.rmSync(scratch, { recursive: true, force: true });
		if (!fs.readdirSync(output).length) fs.rmdirSync(output);
	}
}

export async function evaluateArchive(
	directory,
	output,
	requestedDesign,
	dates = {},
) {
	if ((dates.from === undefined) !== (dates.to === undefined))
		throw new Error("Set both historical origin and holdout boundary");
	if (dates.from !== undefined)
		requestedDesign = {
			...requestedDesign,
			study_start_ms: hourTime(dates.from),
			holdout_start_ms: hourTime(dates.to),
		};
	const m = JSON.parse(fs.readFileSync(path.join(directory, "manifest.json")));
	const file = path.join(directory, "decisions.jsonl");
	if (
		m.schema_version !== 1 ||
		m.profile !== BOOK_PROFILE ||
		m.availability_mode !== ARCHIVE_MODE ||
		canonical(m.columns) !== canonical(featureSchemas[BOOK_PROFILE]) ||
		m.feature_artifact_sha256 !== featureHash() ||
		m.decisions_sha256 !== (await fileHash(file)) ||
		m.minute_sources_sha256 !==
			(await fileHash(path.join(directory, "minute-sources.jsonl")))
	)
		throw new Error("Incompatible historical dataset or checksum mismatch");
	const design = evaluationDesign({
		...requestedDesign,
		availability_mode: ARCHIVE_MODE,
		dataset_manifest_sha256: hash(m),
	});
	if (
		design.feature_profile !== BOOK_PROFILE ||
		!Number.isSafeInteger(design.study_start_ms) ||
		design.horizon_ms !== BAR
	)
		throw new Error(
			"Historical design requires the 13-input profile, explicit origin and five-minute horizon",
		);
	const rows = [];
	for await (const row of lines(file)) {
		if (
			!row.accepted ||
			row.at_ms < design.study_start_ms ||
			row.label_end_ms >= design.holdout_start_ms
		)
			continue;
		if (
			row.publication.archive_minutes_sha256 !== m.minutes_sha256 ||
			!archiveEligibility(row.publication).eligible ||
			canonical(vector(row.publication, BOOK_PROFILE)) !== canonical(row.x) ||
			!Number.isFinite(row.y)
		)
			throw new Error("Historical feature row disagrees with its publication");
		rows.push(row);
	}
	rows.sort((a, b) => a.at_ms - b.at_ms);
	fs.mkdirSync(output);
	const result = evaluateRows(rows, design, m.recording_spans);
	result.columns = m.columns;
	result.recording_spans = m.recording_spans;
	result.availability_mode = ARCHIVE_MODE;
	result.dataset_manifest_sha256 = hash(m);
	for (const [i, fold] of result.folds.entries()) {
		const dir = path.join(output, "fold-" + (i + 1));
		fs.mkdirSync(dir);
		for (const [name, artifact] of Object.entries(fold.models))
			save(path.join(dir, name + ".json"), artifact);
	}
	save(path.join(output, "evaluation.json"), result);
	return {
		output,
		status: result.status,
		labeled_rows: rows.length,
		trained_folds: result.folds.length,
		rejected_folds: result.rejected_folds.length,
	};
}
