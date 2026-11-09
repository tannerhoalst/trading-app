#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";
import { loadConfig, validateConfig } from "./config.js";
import { runReplay, runShadow, verifyReplay } from "./runtime.js";
import { compileBundle, writeTape, lines, verifyTape } from "./tape.js";
import { demoEvents } from "./demo.js";
import { canonical } from "./canonical.js";
import { labeledRows, evaluateRows } from "./evaluate.js";
import { recoverLock } from "./audit.js";
import { compareModels } from "./benchmarks.js";
const { values: a, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    output: { type: "string" },
    tape: { type: "string" },
    bundle: { type: "string" },
    run: { type: "string" },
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
    "Usage: cli.mjs demo|compile|replay|benchmarks|shadow|verify|recover-lock|evaluate [options]",
  );
const requireOption = (name) => {
  if (!a[name]) throw new Error(`--${name} is required`);
  return a[name];
};
const config = loadConfig(a.config);
let result;
if (command === "recover-lock") result = recoverLock(requireOption("run"));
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
  const tape = requireOption("tape"),
    source = await verifyTape(tape),
    events = [];
  for await (const e of lines(path.join(tape, "tape.jsonl"))) {
    events.push(e);
    if (events.length > 200000)
      throw new Error("Label evaluation limit; partition the tape");
  }
  const design = JSON.parse(fs.readFileSync(requireOption("design"), "utf8"));
  result = {
    ...evaluateRows(
      labeledRows(
        events.filter((e) => e.available_at_ms < design.holdout_start_ms),
        {
          horizon_ms: design.horizon_ms ?? 300000,
          entry_latency_ms:
            config.decision_latency_ms +
            config.transport_latency_ms +
            config.ack_latency_ms,
          taker_fee_bps: config.taker_fee_bps,
          impact_bps: config.impact_bps,
          order_ttl_ms: config.order_ttl_ms,
          max_market_age_ms: config.risk.max_market_age_ms,
        },
      ),
      design,
    ),
    source,
  };
  fs.mkdirSync(requireOption("output"));
  for (let index = 0; index < result.folds.length; index++) {
    const fold = result.folds[index],
      output = path.join(a.output, `fold-${index + 1}`);
    fs.mkdirSync(output);
    fs.writeFileSync(
      path.join(output, "model.json"),
      canonical(fold.model) + "\n",
      { flag: "wx" },
    );
    const tape = path.join(output, "tape");
    await writeTape(
      tape,
      [
        ...events.filter(
          (e) =>
            e.available_at_ms >= fold.start_ms &&
            e.available_at_ms < fold.end_ms,
        ),
        {
          id: `fold-end:${index}`,
          type: "clock",
          available_at_ms: fold.end_ms,
        },
      ],
      {
        parent_tape: source.tape_sha256,
        fold_start_ms: fold.start_ms,
        fold_end_ms: fold.end_ms,
        holdout_opened: false,
        promotion_eligible: false,
        synthetic: source.synthetic ?? false,
      },
    );
    fold.execution = await compareModels({
      tape,
      output,
      config,
      trainedArtifact: fold.model,
    });
  }
  fs.writeFileSync(
    path.join(a.output, "evaluation.json"),
    canonical(result) + "\n",
    { flag: "wx" },
  );
} else throw new Error("Unknown command; live execution is not implemented");
console.log(JSON.stringify(result, null, 2));
if (result.status === "failed") process.exitCode = 1;
