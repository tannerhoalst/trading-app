import fs from "node:fs";
import path from "node:path";
import { Engine } from "./engine.js";
import { Audit, immutableReport, readAudit, syncDirectory } from "./audit.js";
import { model, MODEL_VERSION } from "./models.js";
import { featureHash, lines, verifyTape } from "./tape.js";
import { hash, canonical } from "./canonical.js";
import { FEATURE_FILES } from "../market-features/index.js";
import { createHash } from "node:crypto";

function bundleSources(output, metadata) {
	const root = path.join(output, "artifact"),
		manifest = {};
	const labFiles = fs
		.readdirSync(new URL(".", import.meta.url))
		.filter((name) => /\.(js|mjs|json)$/.test(name));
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
			.filter((name) => /\.(js|mjs)$/.test(name))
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
			.filter((n) => /\.(js|mjs)$/.test(n))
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
	let count = 0,
		lastHash = "";
	const records = readAudit(directory);
	for (const record of records) {
		count++;
		lastHash = record.checksum;
		const output = engine.consume(record.payload.input);
		if (canonical(output) !== canonical(record.payload.outputs))
			throw new Error(`Decision replay divergence at ${record.sequence}`);
	}
	return {
		passed: true,
		records: count,
		audit_hash: lastHash,
		report: engine.report(),
	};
}
export async function runShadow({
	api,
	output,
	config,
	seconds = 60,
	interval_ms = 1000,
	resume = false,
	modelName = "trend",
	controlFile,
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
	const candidate = model(modelName),
		metadata = identity(config, candidate, {
			kind: "live-feature-publications",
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
		lastWall = Date.now(),
		lastMono = performance.now(),
		counter = 0;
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
		const started = performance.now();
		while (!stopped && performance.now() - started < seconds * 1000) {
			let now = Date.now(),
				mono = performance.now();
			if (
				now < previous ||
				now - lastWall > 15000 ||
				Math.abs(now - lastWall - (mono - lastMono)) > 2000
			)
				throw new Error("Shadow clock discontinuity or observation gap");
			lastWall = now;
			lastMono = mono;
			let input;
			if (controlFile && fs.existsSync(controlFile)) {
				const command = JSON.parse(fs.readFileSync(controlFile, "utf8"));
				if (!command.id)
					throw new Error("Control requires persistent unique id");
				input = { ...command, type: "control", available_at_ms: now };
				// Controls are one-way latches. A repeated file must retain the original event time.
				if (!engine.events.has(input.id)) {
					audit.append({ input, outputs: engine.consume(input) });
					previous = now;
				}
			}
			try {
				const response = await fetch(
					new URL(
						"/api/markets/BTCUSDT/research/features?timeframe=5m&require_eligible=false",
						url,
					),
					{ signal: AbortSignal.timeout(5000) },
				);
				if (!response.ok) throw new Error(`feature HTTP ${response.status}`);
				const publication = await response.json();
				now = Date.now();
				if (now < previous) throw new Error("Shadow clock regressed");
				input = {
					id: `publication:${now}:${counter++}`,
					type: "feature",
					available_at_ms: now,
					publication,
				};
			} catch (error) {
				now = Date.now();
				input = {
					id: `unavailable:${now}:${counter++}`,
					type: "control",
					action: "halt_entries",
					reason: error.message,
					available_at_ms: now,
				};
			}
			audit.append({ input, outputs: engine.consume(input) });
			previous = now;
			// Decision time is the actual next local clock observation, not the publication's timestamp.
			await new Promise((r) => setTimeout(r, config.decision_latency_ms));
			const tick = {
				id: `clock:${Date.now()}:${counter++}`,
				type: "clock",
				available_at_ms: Date.now(),
			};
			audit.append({ input: tick, outputs: engine.consume(tick) });
			previous = tick.available_at_ms;
			await new Promise((r) =>
				setTimeout(
					r,
					Math.min(
						interval_ms,
						Math.max(0, seconds * 1000 - (performance.now() - started)),
					),
				),
			);
		}
		const report = {
			...engine.report(),
			completed: !stopped,
			elapsed_seconds: (performance.now() - started) / 1000,
			audit_hash: audit.previous,
		};
		immutableReport(output, `report-${audit.sequence}.json`, report);
		return report;
	} finally {
		process.off("SIGINT", stop);
		process.off("SIGTERM", stop);
		audit.close();
	}
}
