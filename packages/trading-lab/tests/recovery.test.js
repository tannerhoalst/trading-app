import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { Engine } from "../engine.js";
import { Audit, recoverLock } from "../audit.js";
import { identity, verifyReplay } from "../runtime.js";
import { loadConfig } from "../config.js";
import { model } from "../models.js";
import { featureHash } from "../tape.js";
import { canonical, hash } from "../canonical.js";
import { START, market } from "../demo.js";

test("SIGKILL after a durable submission replays exactly and creates no duplicate economic order", () => {
	const root = fs.mkdtempSync(path.join(os.tmpdir(), "paper-crash-")),
		directory = path.join(root, "run");
	const script = `
 import {Engine} from './packages/trading-lab/engine.js';
 import {Audit} from './packages/trading-lab/audit.js';
 import {identity} from './packages/trading-lab/runtime.js';
 import {loadConfig} from './packages/trading-lab/config.js';
 import {model} from './packages/trading-lab/models.js';
 import {featureHash} from './packages/trading-lab/tape.js';
 import {hash} from './packages/trading-lab/canonical.js';
 import {START,market,publication} from './packages/trading-lab/demo.js';
 const c=loadConfig(),m=model('passive'),metadata=identity(c,m,{fixture:'crash'});
 const audit=new Audit(process.argv[1],metadata),engine=new Engine({config:c,model:m,featureArtifact:featureHash(),runId:hash(metadata)});
 for(const input of [market(START),{id:'feature',type:'feature',available_at_ms:START+100,publication:publication(START)},{id:'clock',type:'clock',available_at_ms:START+125}])
  audit.append({input,outputs:engine.consume(input)});
 process.kill(process.pid,'SIGKILL');`;
	try {
		const child = spawnSync(
			process.execPath,
			["--input-type=module", "-e", script, directory],
			{
				cwd: new URL("../../../", import.meta.url),
				encoding: "utf8",
				timeout: 15000,
			},
		);
		assert.equal(child.signal, "SIGKILL", child.stderr);
		assert.equal(verifyReplay(directory).report.orders, 1);
		assert.equal(recoverLock(directory).last_sequence, 3);
		const c = loadConfig(),
			m = model("passive"),
			metadata = identity(c, m, { fixture: "crash" });
		const audit = new Audit(directory, metadata, { resume: true }),
			engine = new Engine({
				config: c,
				model: m,
				featureArtifact: featureHash(),
				runId: hash(metadata),
			});
		for (const record of audit.records())
			assert.equal(
				canonical(engine.consume(record.payload.input)),
				canonical(record.payload.outputs),
			);
		const input = market(START + 300);
		audit.append({ input, outputs: engine.consume(input) });
		audit.close();
		const restored = verifyReplay(directory);
		assert.equal(restored.report.orders, 1);
		assert.equal(restored.report.fills, 1);
		assert.equal(restored.report.ledger.position, "0.00100000");
	} finally {
		fs.rmSync(root, { recursive: true, force: true });
	}
});
