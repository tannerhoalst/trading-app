import fs from "node:fs";
import path from "node:path";
import { Engine } from "./engine.js";
import { Audit, immutableReport, readAudit, syncDirectory } from "./audit.js";
import { BOOK_PROFILE, model, MODEL_VERSION } from "./models.js";
import { featureHash, lines, verifyTape } from "./tape.js";
import { hash, canonical } from "./canonical.js";
import { FEATURE_FILES } from "../market-features/index.js";
import { firstDecision, decisionSchedule } from "./schedule.js";
import { createHash } from "node:crypto";

function bundleSources(output, metadata) {
	const root = path.join(output, "artifact"),
		manifest = {};
	const labFiles = fs
		.readdirSync(new URL(".", import.meta.url))
		.filter((name) => /\.(js|mjs|json|py|txt)$/.test(name));
	for (const [group, files, base] of [
		[
			"trading-lab",
			[...labFiles, "config/btc-paper.json"],
			new URL(".", import.meta.url),
		],
		[
			"market-features",
			FEATURE_FILES,
			new URL("../market-features/", import.meta.url),
		],
	]) {
		for (const name of files) {
			const target = path.join(root, group, name),
				bytes = fs.readFileSync(new URL(name, base));
			fs.mkdirSync(path.dirname(target), { recursive: true });
			const fd = fs.openSync(target, "wx");
			try {
				fs.writeFileSync(fd, bytes);
				fs.fsyncSync(fd);
			} finally {
				fs.closeSync(fd);
			}
			manifest[`${group}/${name}`] = createHash("sha256")
				.update(bytes)
				.digest("hex");
		}
	}
	const copiedEngine = hash(
		labFiles
			.filter((name) => /\.(js|mjs|json|py|txt)$/.test(name))
			.sort()
			.map((name) => [
				name,
				fs.readFileSync(path.join(root, "trading-lab", name), "utf8"),
			]),
	);
	const copiedFeatures = createHash("sha256")
		.update(
			Buffer.concat(
				FEATURE_FILES.map((name) =>
					fs.readFileSync(path.join(root, "market-features", name)),
				),
			),
		)
		.digest("hex");
	if (
		copiedEngine !== metadata.engine_sha256 ||
		copiedFeatures !== metadata.feature_artifact_sha256
	)
		throw new Error("Source changed while pinning artifact");
	immutableReport(root, "manifest.json", manifest);
	for (const directory of [
		"trading-lab/config",
		"trading-lab",
		"market-features",
		"",
	])
		syncDirectory(path.join(root, directory));
	syncDirectory(output);
}
export function codeHash() {
	return hash(
		fs
			.readdirSync(new URL(".", import.meta.url))
			.filter((n) => /\.(js|mjs|json|py|txt)$/.test(n))
			.sort()
			.map((n) => [n, fs.readFileSync(new URL(n, import.meta.url), "utf8")]),
	);
}
export function identity(config, candidate, source) {
	return {
		schema_version: 1,
		engine_sha256: codeHash(),
		feature_artifact_sha256: featureHash(),
		node_version: process.version,
		config,
		config_sha256: hash(config),
		model: candidate.artifact,
		model_id: candidate.id,
		source,
	};
}
export async function runReplay({
	tape,
	output,
	config,
	modelName = "trend",
	artifact = null,
}) {
	if (
		artifact &&
		(artifact.schema_version !== 1 || artifact.version !== MODEL_VERSION)
	)
		throw new Error("Incompatible model artifact");
	const source = await verifyTape(tape),
		candidate = artifact ? model(artifact.name, artifact) : model(modelName);
	const metadata = identity(config, candidate, source),
		runId = hash(metadata);
	const audit = new Audit(output, metadata),
		engine = new Engine({
			config,
			model: candidate,
			featureArtifact: featureHash(),
			runId,
		});
	let currentInput = null;
	try {
		bundleSources(output, metadata);
		for await (const input of lines(path.join(tape, "tape.jsonl"))) {
			currentInput = input;
			const outputs = engine.consume(input);
			audit.append({ input, outputs });
		}
		const report = {
			...engine.report(),
			run_id: runId,
			audit_hash: audit.previous,
			source,
			engine_sha256: metadata.engine_sha256,
		};
		immutableReport(output, "report.json", report);
		return report;
	} catch (error) {
		immutableReport(output, "failure.json", {
			error: error.message,
			input: currentInput,
			last_committed_audit_hash: audit.previous,
		});
		throw error;
	} finally {
		engine.events.close();
		audit.close();
	}
}
export function verifyReplay(directory) {
	const metadata = JSON.parse(
		fs.readFileSync(path.join(directory, "run.json"), "utf8"),
	);
	if (
		metadata.engine_sha256 !== codeHash() ||
		metadata.feature_artifact_sha256 !== featureHash() ||
		metadata.node_version !== process.version
	)
		throw new Error(
			"Replay requires the pinned engine, feature artifact and Node runtime",
		);
	const candidate = model(metadata.model.name, metadata.model);
	const engine = new Engine({
		config: metadata.config,
		model: candidate,
		featureArtifact: metadata.feature_artifact_sha256,
		runId: hash(metadata),
	});
	const decisionGrid = createHash("sha256");
	let count = 0,
		lastHash = "";
	try {
		const records = readAudit(directory);
		for (const record of records) {
			count++;
			lastHash = record.checksum;
			const output = engine.consume(record.payload.input);
			for (const event of output)
				if (event.kind === "decision" && event.eligible)
					decisionGrid.update(
						canonical([event.publication.input_cutoff_ms, event.at_ms]) + "\n",
					);
			if (canonical(output) !== canonical(record.payload.outputs))
				throw new Error(`Decision replay divergence at ${record.sequence}`);
		}
		return {
			passed: true,
			decision_grid_sha256: decisionGrid.digest("hex"),
			records: count,
			audit_hash: lastHash,
			report: engine.report(),
		};
	} finally {
		engine.events.close();
	}
}
export async function runShadow({
	api,
	output,
	config,
	seconds = 60,
	interval_ms = 1000,
	resume = false,
	modelName = "trend",
	artifact = null,
	controlFile,
	clock = {
		now: Date.now,
		monotonic: () => performance.now(),
		sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
	},
	request = fetch,
}) {
	if (config.mode !== "shadow")
		throw new Error(
			"Live observations require shadow mode; no execution transport exists",
		);
	const url = new URL(api);
	if (
		!["http:", "https:"].includes(url.protocol) ||
		url.username ||
		url.password
	)
		throw new Error("Invalid market-data URL");
	if (
		artifact &&
		(artifact.version !== MODEL_VERSION || artifact.schema_version !== 1)
	)
		throw new Error("Incompatible shadow model");
	const candidate = artifact
			? model(artifact.name, artifact)
			: model(modelName),
		metadata = identity(config, candidate, {
			kind: "scheduled-features-and-observed-bbo",
			schedule: decisionSchedule,
			api: url.origin,
		});
	const audit = new Audit(output, metadata, { resume }),
		engine = new Engine({
			config,
			model: candidate,
			featureArtifact: featureHash(),
			runId: hash(metadata),
		});
	let stopped = false,
		previous = 0,
		lastWall = clock.now(),
		lastMono = clock.monotonic();
	const append = (event) => {
		if (event.available_at_ms < previous)
			throw new Error("Shadow clock regressed");
		audit.append({ input: event, outputs: engine.consume(event) });
		previous = event.available_at_ms;
	};
	const event = (type, fields = {}) => ({
		id: type + ":" + audit.sequence,
		type,
		available_at_ms: clock.now(),
		...fields,
	});
	const get = async (endpoint) => {
		const response = await request(
			new URL("/api/markets/BTCUSDT/" + endpoint, url),
			{ signal: AbortSignal.timeout(1500) },
		);
		if (!response.ok) throw new Error(endpoint + " HTTP " + response.status);
		return response.json();
	};
	const stop = () => {
		stopped = true;
	};
	process.on("SIGINT", stop);
	process.on("SIGTERM", stop);
	try {
		if (!resume) bundleSources(output, metadata);
		for (const record of audit.records()) {
			if (
				canonical(engine.consume(record.payload.input)) !==
				canonical(record.payload.outputs)
			)
				throw new Error("Shadow resume parity failure");
			previous = Math.max(previous, record.payload.input.available_at_ms);
		}
		const started = clock.monotonic();
		const deadline = config.risk.max_publication_age_ms;
		let slot = firstDecision(clock.now() - deadline);
		let bookUnavailable = false;
		if (
			resume &&
			previous &&
			clock.now() - previous > config.risk.max_market_age_ms
		) {
			append(event("disconnect", { reason: "shadow_observation_resumed" }));
			bookUnavailable = true;
		}
		while (!stopped && clock.monotonic() - started < seconds * 1000) {
			const now = clock.now(),
				mono = clock.monotonic();
			if (
				now < previous ||
				now - lastWall > 15000 ||
				Math.abs(now - lastWall - (mono - lastMono)) > 2000
			)
				throw new Error("Shadow clock discontinuity or observation gap");
			lastWall = now;
			lastMono = mono;
			if (controlFile && fs.existsSync(controlFile)) {
				const command = JSON.parse(fs.readFileSync(controlFile, "utf8"));
				if (!command.id)
					throw new Error("Control requires persistent unique id");
				if (!engine.events.has(command.id))
					append({ ...command, type: "control", available_at_ms: now });
			}
			let quote, quoteError;
			try {
				quote = await get("orderbook/quote");
				if (
					!quote.id?.startsWith("book:") ||
					quote.type !== "market" ||
					quote.liquidity !== "observed_best_bid_ask" ||
					!Number.isSafeInteger(quote.available_at_ms) ||
					quote.available_at_ms < quote.exchange_at_ms ||
					quote.available_at_ms > clock.now() ||
					!quote.capture_id ||
					!Number.isSafeInteger(quote.gap_count)
				)
					throw new Error("Invalid observed book receipt");
			} catch (error) {
				quoteError = error.message;
			}
			if (quoteError) {
				if (!bookUnavailable)
					append(event("disconnect", { reason: quoteError }));
				bookUnavailable = true;
			} else {
				bookUnavailable = false;
				if (
					engine.market &&
					(engine.market.capture_id !== quote.capture_id ||
						engine.market.gap_count !== quote.gap_count)
				)
					append(event("disconnect", { reason: "book_capture_gap" }));
				if (!engine.events.has(quote.id))
					append({
						...quote,
						source_available_at_ms: quote.available_at_ms,
						available_at_ms: clock.now(),
					});
			}
			if (clock.now() >= slot) {
				const id = "feature:" + slot;
				if (engine.events.has(id)) slot += decisionSchedule.interval_ms;
				else {
					let publication,
						reason = "scheduled publication deadline elapsed";
					if (clock.now() <= slot + deadline) {
						try {
							publication = await get(
								"research/features?timeframe=5m&require_eligible=false&scheduled_at_ms=" +
									slot +
									(candidate.artifact.profile === BOOK_PROFILE
										? "&include_orderbook=true"
										: ""),
							);
							if (
								publication.input_cutoff_ms !== slot ||
								publication.timeframe !== "5m" ||
								publication.durable_available_at_ms > slot
							)
								throw new Error(
									"Feature publication does not match decision slot",
								);
						} catch (error) {
							publication = null;
							reason = error.message;
						}
					}
					if (publication && clock.now() <= slot + deadline) {
						append(event("feature", { id, publication }));
						await clock.sleep(config.decision_latency_ms);
						append(event("clock"));
						slot += decisionSchedule.interval_ms;
					} else if (clock.now() >= slot + deadline) {
						append(event("clock", { id, missed_slot_ms: slot, reason }));
						slot += decisionSchedule.interval_ms;
					}
				}
			}
			await clock.sleep(
				Math.min(
					interval_ms,
					Math.max(0, seconds * 1000 - (clock.monotonic() - started)),
				),
			);
		}
		append(event("clock", { reason: "end_of_shadow_observation" }));
		const report = {
			...engine.report(),
			completed: !stopped,
			elapsed_seconds: (clock.monotonic() - started) / 1000,
			audit_hash: audit.previous,
		};
		immutableReport(output, `report-${audit.sequence}.json`, report);
		return report;
	} finally {
		process.off("SIGINT", stop);
		process.off("SIGTERM", stop);
		engine.events.close();
		audit.close();
	}
}
