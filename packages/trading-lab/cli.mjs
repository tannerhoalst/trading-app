#!/usr/bin/env node
import { createHash } from "node:crypto";

import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";
import { loadConfig, validateConfig } from "./config.js";
import { runReplay, runShadow, verifyReplay, codeHash } from "./runtime.js";
import { compileBundle, writeTape, lines, verifyTape } from "./tape.js";
import { demoEvents } from "./demo.js";
import { featureSchemas } from "./models.js";
import { canonical } from "./canonical.js";
import { labelCollector, evaluateRows, evaluationDesign } from "./evaluate.js";
import { recoverLock } from "./audit.js";
import { shadowCoverage } from "./shadowCoverage.js";
import { DecisionCoverage, RecordingCoverage } from "./coverage.js";
import { exportArchive, evaluateArchive } from "./historical.js";
import { compareModels, compareWeeks } from "./benchmarks.js";
const { values: a, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    output: { type: "string" },
    cache: { type: "string" },
    books: { type: "string" },
    offline: { type: "boolean" },
    dataset: { type: "string" },
    tape: { type: "string" },
    bundle: { type: "string", multiple: true },
    run: { type: "string" },
    from: { type: "string" },
    to: { type: "string" },
    config: { type: "string" },
    model: { type: "string", default: "trend" },
    artifact: { type: "string" },
    api: { type: "string", default: "http://127.0.0.1:3000" },
    seconds: { type: "string", default: "60" },
    resume: { type: "boolean", default: false },
    control: { type: "string" },
    design: { type: "string" },
  },
});
const command = positionals[0];
if (positionals.length !== 1)
  throw new Error(
    "Usage: cli.mjs demo|compile|replay|benchmarks|shadow|verify|recover-lock|coverage|evaluate|backfill|evaluate-archive [options]",
  );
const requireOption = (name) => {
  if (!a[name]) throw new Error(`--${name} is required`);
  return a[name];
};
const config = loadConfig(a.config);
let result;
if (command === "backfill") {
  for (const option of ["from", "to", "output", "cache"]) requireOption(option);
  result = await exportArchive(a, config);
} else if (command === "evaluate-archive")
  result = await evaluateArchive(
    requireOption("dataset"),
    requireOption("output"),
    JSON.parse(fs.readFileSync(requireOption("design"))),
    { from: a.from, to: a.to },
  );
else if (command === "recover-lock") result = recoverLock(requireOption("run"));
else if (command === "coverage")
  result = shadowCoverage(
    requireOption("run"),
    a.from !== undefined || a.to !== undefined
      ? {
          from_ms: Number(requireOption("from")),
          to_ms: Number(requireOption("to")),
        }
      : undefined,
  );
else if (command === "verify") result = verifyReplay(requireOption("run"));
else if (command === "compile")
  result = await compileBundle(
    requireOption("bundle"),
    requireOption("output"),
    config,
  );
else if (command === "replay")
  result = await runReplay({
    tape: requireOption("tape"),
    output: requireOption("output"),
    config,
    modelName: a.model,
    artifact: a.artifact
      ? JSON.parse(fs.readFileSync(a.artifact, "utf8"))
      : null,
  });
else if (command === "shadow") {
  const seconds = Number(a.seconds);
  if (!Number.isSafeInteger(seconds) || seconds < 1 || seconds > 31 * 86400)
    throw new Error("Invalid shadow duration");
  result = await runShadow({
    api: a.api,
    output: requireOption("output"),
    config: validateConfig({ ...config, mode: "shadow" }),
    seconds,
    resume: a.resume,
    modelName: a.model,
    artifact: a.artifact
      ? JSON.parse(fs.readFileSync(a.artifact, "utf8"))
      : null,
    controlFile: a.control,
  });
} else if (command === "demo" || command === "benchmarks") {
  const output = requireOption("output");
  fs.mkdirSync(output);
  let tape = a.tape;
  if (command === "demo") {
    tape = path.join(output, "fixture");
    await writeTape(tape, demoEvents(), {
      synthetic: true,
      promotion_eligible: false,
      execution_model: "synthetic-depth-fixture",
    });
  } else requireOption("tape");
  result = await compareModels({ tape, output, config });
} else if (command === "evaluate") {
  if (a.tape && a.bundle)
    throw new Error("Select a tape or consecutive raw bundles");
  const expectedEngine = codeHash();
  const out = requireOption("output");
  const tape = a.bundle
    ? path.join(out, "combined-tape")
    : requireOption("tape");
  fs.mkdirSync(out);
  if (a.bundle) await compileBundle(a.bundle, tape, config);
  const source = await verifyTape(tape);
  const design = evaluationDesign(
    JSON.parse(fs.readFileSync(requireOption("design"), "utf8")),
  );
  design.feature_profile ??= "aggregate_relative_book";
  const file = path.join(tape, "tape.jsonl");
  const coverage = new DecisionCoverage(source.settings);
  const recording = new RecordingCoverage(coverage.schedule.interval_ms);
  let firstEvent = null,
    lastEvent = null;
  fs.writeFileSync(
    path.join(a.output, "design.json"),
    canonical(design) + "\n",
    { flag: "wx" },
  );
  const reasons = {},
    missingFeeds = {};
  const datasetDigest = createHash("sha256");
  const rowsFile = fs.openSync(path.join(a.output, "decisions.jsonl"), "wx");
  let decisions = 0;
  const collector = labelCollector(
    {
      ...config,
      ...config.risk,
      feature_profile: design.feature_profile,
      horizon_ms: design.horizon_ms,
    },
    (row) => {
      coverage.record(row);
      for (const reason of new Set(row.reasons)) {
        reasons[reason] = (reasons[reason] ?? 0) + 1;
      }
      for (const feed of row.missing_trade_feeds)
        missingFeeds[feed] = (missingFeeds[feed] ?? 0) + 1;
      const line = canonical(row) + "\n";
      fs.writeFileSync(rowsFile, line);
      datasetDigest.update(line);
      decisions++;
    },
  );
  let rows;
  try {
    for await (const e of lines(file)) {
      if (e.available_at_ms >= design.holdout_start_ms) break;
      firstEvent ??= e.available_at_ms;
      lastEvent = e.available_at_ms;
      recording.observe(e);
      if (e.available_at_ms >= (design.study_start_ms ?? 0))
        collector.consume(e);
    }
    rows = collector.finish();
    fs.fsyncSync(rowsFile);
  } finally {
    fs.closeSync(rowsFile);
  }
  const spans = recording.spans(
    source.recording_spans ??
      (source.observed_quote_span ? [source.observed_quote_span] : undefined),
  );
  const from = Math.max(
    source.source_manifest?.from_ms ?? firstEvent ?? 0,
    design.study_start_ms ?? 0,
  );
  const to = Math.min(
    (source.source_manifest?.to_ms ?? lastEvent ?? 0) + 1,
    design.holdout_start_ms,
  );
  result = {
    ...evaluateRows(rows, design, spans, coverage.schedule),
    recording_spans: spans,
    source,
    columns: featureSchemas[design.feature_profile],
    decisions,
    decisions_sha256: datasetDigest.digest("hex"),
    engine_sha256: expectedEngine,
    execution_config: config,
    labeled_rows: rows.length,
    utc_daily_coverage: coverage.daily(from, to),
    rejection_counts: reasons,
    missing_trade_feeds: missingFeeds,
  };
  for (const fold of [...result.folds, ...result.rejected_folds])
    fold.decision_coverage = coverage.count(fold.start_ms, fold.end_ms);
  const iterator = lines(file)[Symbol.asyncIterator]();
  let head = await iterator.next();
  let previousQuote = null,
    previousGap = null;
  function trackBook(event) {
    if (event.type === "market") previousQuote = event;
    if (event.type === "disconnect") {
      previousGap = event;
      previousQuote = null;
    }
  }
  async function* foldEvents(fold, index) {
    while (!head.done && head.value.available_at_ms < fold.start_ms) {
      trackBook(head.value);
      head = await iterator.next();
    }
    // A fold starts with a flat account and the execution market already known at its boundary.
    if (
      previousGap &&
      fold.start_ms - previousGap.available_at_ms <
        config.risk.reconnect_cooldown_ms
    )
      yield previousGap;
    if (
      previousQuote &&
      fold.start_ms - previousQuote.exchange_at_ms <=
        config.risk.max_market_age_ms
    )
      yield previousQuote;
    while (!head.done && head.value.available_at_ms < fold.end_ms) {
      trackBook(head.value);
      yield head.value;
      head = await iterator.next();
    }
    yield {
      id: "fold-end:" + index,
      type: "clock",
      available_at_ms: fold.end_ms,
    };
  }
  for (let index = 0; index < result.folds.length; index++) {
    const fold = result.folds[index],
      output = path.join(a.output, `fold-${index + 1}`);
    fs.mkdirSync(output);
    for (const [name, artifact] of Object.entries({
      model: fold.model,
      ...fold.models,
    }))
      fs.writeFileSync(
        path.join(output, name + ".json"),
        canonical(artifact) + "\n",
        { flag: "wx" },
      );
    const tape = path.join(output, "tape");
    await writeTape(tape, foldEvents(fold, index), {
      parent_tape: source.tape_sha256,
      execution_model: source.execution_model ?? "unspecified",
      fold_start_ms: fold.start_ms,
      fold_end_ms: fold.end_ms,
      holdout_opened: false,
      promotion_eligible: false,
      synthetic: source.synthetic ?? false,
    });
    fold.execution = await compareModels({
      tape,
      output,
      config,
      trainedArtifacts: fold.models,
      expectedEngine,
    });
    if (fold.execution.status === "failed") result.status = "failed";
  }
  await iterator.return();
  if (codeHash() !== expectedEngine)
    throw new Error("Evaluation engine changed during the study");
  result.weekly_comparison = compareWeeks(result);
  fs.writeFileSync(
    path.join(a.output, "evaluation.json"),
    canonical(result) + "\n",
    { flag: "wx" },
  );
} else throw new Error("Unknown command; live execution is not implemented");
console.log(JSON.stringify(result, null, 2));
if (result.status === "failed") process.exitCode = 1;
