import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { Ledger } from "../ledger.js";
import { Engine } from "../engine.js";
import { loadConfig, validateConfig } from "../config.js";
import { decimal, qty, format } from "../fixed.js";
import { model, fitRidge } from "../models.js";
import { canonical } from "../canonical.js";
import { Audit, readAudit } from "../audit.js";
import { START, publication, market, demoEvents } from "../demo.js";
import { featureHash, writeTape } from "../tape.js";
import { runReplay, verifyReplay } from "../runtime.js";
import { chronologicalFolds, evaluateRows } from "../evaluate.js";
const setup = (patch = {}, name = "passive") =>
	new Engine({
		config: { ...loadConfig(), ...patch },
		model: model(name),
		featureArtifact: featureHash(),
	});
const tick = (at, id = `clock:${at}`) => ({
	id,
	type: "clock",
	available_at_ms: at,
});
const feature = (at, p = publication(at)) => ({
	id: `feature:${at}`,
	type: "feature",
	available_at_ms: at + 100,
	publication: p,
});
function enter(e, size = "1.00000000") {
	e.consume(market(START));
	e.consume(feature(START));
	e.consume(tick(START + 125));
	return e.consume(market(START + 300, 70000, size));
}
const control = (at, action) => ({
	id: `control:${at}`,
	type: "control",
	available_at_ms: at,
	action,
});

test("decimal precision is explicit and accounting closes exactly through partial close and reversal", () => {
	assert.throws(() => decimal(0.1));
	assert.throws(() => qty("0.000000001"));
	assert.equal(format(decimal("0.1")), "0.100000");
	const l = new Ledger("1000");
	const fill = (id, side, quantity, price, fee = "1") =>
		l.applyFill({ id, side, quantity, price, fee });
	fill("a", "buy", "2", "100");
	fill("b", "sell", "1", "110");
	assert.equal(l.position, qty("1"));
	assert.equal(l.realized, decimal("10"));
	assert.equal(l.cash, decimal("1008"));
	fill("c", "sell", "2", "90");
	assert.equal(l.position, qty("-1"));
	assert.equal(l.cost, decimal("90"));
	assert.equal(l.realized, 0n);
	fill("d", "buy", "1", "80");
	assert.equal(l.position, 0n);
	assert.equal(l.cash, decimal("1006"));
	assert.equal(l.cost, 0n);
	assert.equal(fill("d", "buy", "1", "80"), false);
	assert.throws(() => fill("d", "buy", "1", "81"), /Conflicting/);
});
test("funding signs, rounding and duplicate settlement identities are correct", () => {
	const l = new Ledger("1000");
	l.applyFill({
		id: "fill",
		side: "buy",
		quantity: "1",
		price: "100",
		fee: "0",
	});
	const event = { id: "funding", rate: "0.01000000", mark_price: "100" };
	assert.equal(l.settle(event), true);
	assert.equal(l.cash, decimal("999"));
	assert.equal(l.settle(event), false);
	assert.throws(
		() => l.settle({ ...event, rate: "0.02000000" }),
		/Conflicting/,
	);
	l.applyFill({
		id: "flip",
		side: "sell",
		quantity: "2",
		price: "100",
		fee: "0",
	});
	l.settle({ ...event, id: "next" });
	assert.equal(l.cash, decimal("1000"));
});
test("fixed-point ledger conserves cash under many partial round trips", () => {
	const l = new Ledger("10000");
	let expected = decimal("10000");
	for (let i = 0; i < 100; i++) {
		const entry = 70000 + i,
			exit = entry + 3;
		l.applyFill({
			id: "b" + i,
			side: "buy",
			quantity: "0.00100000",
			price: String(entry),
			fee: "0.01",
		});
		for (let j = 0; j < 10; j++)
			l.applyFill({
				id: `s${i}:${j}`,
				side: "sell",
				quantity: "0.00010000",
				price: String(exit),
				fee: "0.001",
			});
		expected += decimal("0.003") - decimal("0.02");
		assert.equal(l.cash, expected);
		assert.equal(l.cost, 0n);
	}
});
test("live mode and leverage above full collateralization are rejected", () => {
	assert.throws(
		() => validateConfig({ ...loadConfig(), mode: "live" }),
		/unavailable/,
	);
	assert.throws(
		() =>
			validateConfig({
				...loadConfig(),
				risk: { ...loadConfig().risk, max_leverage_bps: 10001 },
			}),
		/leverage/,
	);
});
test("no fills can use the signal observation or precede decision, transport and acknowledgement", () => {
	const e = setup();
	e.consume(market(START));
	e.consume(feature(START));
	e.consume(tick(START + 125));
	assert.equal(e.orders.size, 1);
	assert.equal(e.stats.fills, 0);
	e.consume(market(START + 200));
	assert.equal(e.stats.fills, 0);
	e.consume({ ...market(START + 300), exchange_at_ms: START });
	assert.equal(e.stats.fills, 0);
	e.consume(market(START + 500));
	assert.equal(e.stats.fills, 1);
	assert.equal(e.ledger.position, qty("0.001"));
});
test("partial fills consume bounded liquidity and IOC remainder is cancelled", () => {
	const e = setup();
	const outputs = enter(e, "0.05000000");
	assert.equal(e.ledger.position, qty("0.0005"));
	assert.equal([...e.orders.values()][0].state, "cancelled");
	assert.ok(outputs.some((o) => o.kind === "fill"));
	assert.ok(outputs.some((o) => o.reason === "ioc_remainder"));
	const before = e.ledger.snapshot();
	assert.deepEqual(e.consume(market(START + 300, 70000, "0.05000000")), []);
	assert.deepEqual(e.ledger.snapshot(), before);
});
test("duplicate client IDs are idempotent; conflicting intent identities fail", () => {
	const e = setup();
	enter(e);
	const o = [...e.orders.values()][0];
	assert.equal(e.submit(o.intent, true), o);
	assert.throws(
		() => e.submit({ ...o.intent, quantity: "0.00200000" }, true),
		/Conflicting/,
	);
	assert.equal(e.orders.size, 1);
});
test("cancellation races cannot fill before acknowledgement or after cancellation takes effect", () => {
	const e = setup();
	e.consume(market(START));
	e.consume(feature(START));
	e.consume(tick(START + 125));
	e.consume(control(START + 126, "cancel_all"));
	e.consume(market(START + 220));
	assert.equal(e.stats.fills, 0);
	e.consume(market(START + 400));
	assert.equal(e.stats.fills, 0);
	assert.equal([...e.orders.values()][0].state, "cancelled");
});
test("reduce-only emergency flatten cannot reverse inventory", () => {
	const e = setup();
	enter(e);
	e.consume(control(START + 400, "flatten"));
	e.consume(market(START + 550));
	e.consume(market(START + 850));
	assert.equal(e.ledger.position, 0n);
	assert.equal(e.risk.halted, "operator");
	e.consume(market(START + 1000));
	assert.equal(e.ledger.position, 0n);
});
test("unknown orders block resubmission until complete account reconciliation", () => {
	const e = setup();
	e.consume(market(START));
	e.consume(feature(START));
	e.consume(tick(START + 125));
	e.consume({
		id: "disconnect",
		type: "disconnect",
		available_at_ms: START + 130,
	});
	const o = [...e.orders.values()][0];
	assert.equal(o.state, "unknown");
	e.consume(market(START + 300));
	const intent = e.intent("second", qty("0.001"));
	e.outputs = [];
	assert.equal(e.submit(intent, true), null);
	assert.ok(e.outputs[0].verdict.reasons.includes("reconciliation_required"));
	const snapshot = e.accountSnapshot();
	snapshot.orders[0].state = "cancelled";
	assert.equal(e.reconcile(snapshot), true);
	assert.equal(o.state, "cancelled");
	const before = e.ledger.snapshot();
	e.reconcile(snapshot);
	assert.deepEqual(e.ledger.snapshot(), before);
});
test("account or order mismatches latch risk and never silently overwrite accounting", () => {
	const e = setup();
	enter(e);
	const before = e.ledger.snapshot();
	const snapshot = e.accountSnapshot();
	snapshot.cash = "999999";
	assert.equal(e.reconcile(snapshot), false);
	assert.equal(e.risk.halted, "reconciliation_failure");
	assert.deepEqual(e.ledger.snapshot(), before);
});
test("daily loss and drawdown halt entries independently of model output", () => {
	const c = loadConfig(),
		e = setup({
			risk: { ...c.risk, max_daily_loss: "0.010000", max_drawdown: "0.020000" },
		});
	enter(e);
	assert.ok(e.risk.halted);
	const before = e.orders.size;
	e.consume(feature(START + 300000));
	e.consume(tick(START + 300125));
	assert.equal(e.orders.size, before);
});
test("every exposure rule and health rule rejects independently", () => {
	for (const [key, value, reason] of [
		["max_order_notional", "50", "order_notional_limit"],
		["max_position_notional", "60", "position_limit"],
		["max_spread_bps", 0, "spread_limit"],
		["max_slippage_bps", 1, "impact_limit"],
		["max_leverage_bps", 1, "collateral_limit"],
	]) {
		const c = loadConfig();
		c.risk;
		const config = { ...c, risk: { ...c.risk, [key]: value } };
		if (key === "max_position_notional") config.risk.max_order_notional = "50";
		const e = setup(config);
		e.consume(market(START));
		e.outputs = [];
		e.submit(e.intent("order", qty("0.001")), true);
		assert.ok(e.outputs[0].verdict.reasons.includes(reason), reason);
	}
	const e = setup();
	e.consume(market(START));
	e.consume(tick(START + 3000));
	e.outputs = [];
	e.submit(e.intent("old", qty("0.001")), true);
	assert.ok(e.outputs[0].verdict.reasons.includes("stale_execution_market"));
});
test("future revisions and future quotes leave earlier decisions byte-identical", () => {
	const prefix = demoEvents(2),
		a = setup(),
		b = setup();
	const first = prefix.flatMap((e) => a.consume(e));
	const second = prefix.flatMap((e) => b.consume(e));
	b.consume(market(START + 900000, 99999));
	assert.equal(canonical(first), canonical(second));
	assert.throws(
		() => b.consume({ ...market(START - 1), id: "late-availability" }),
		/regressed/,
	);
});
test("ineligible publications cannot execute and shadow records actual delayed decision time", () => {
	const e = setup({ mode: "shadow" }),
		p = publication(START);
	p.eligibility.eligible_for_decision = false;
	e.consume(feature(START, p));
	let outputs = e.consume(tick(START + 200));
	assert.ok(outputs.some((o) => o.kind === "decision" && !o.eligible));
	assert.equal(e.orders.size, 0);
	const other = setup({ mode: "shadow" });
	other.consume(feature(START));
	outputs = other.consume(tick(START + 500));
	assert.equal(
		outputs.find((o) => o.kind === "decision").decision_time_ms,
		START + 500,
	);
	assert.equal(other.orders.size, 0);
});
test("stale underlying feeds are independently rejected even if publication claims eligibility", () => {
	const e = setup(),
		p = publication(START);
	p.eligibility.feeds[0].age_ms = 120000;
	e.consume(market(START));
	e.consume(feature(START, p));
	const outputs = e.consume(tick(START + 125));
	assert.ok(outputs.some((o) => o.kind === "decision" && !o.eligible));
	assert.equal(e.orders.size, 0);
});
test("audit chain detects corruption, torn tails and competing writers", () => {
	const root = fs.mkdtempSync(path.join(os.tmpdir(), "trading-audit-")),
		dir = path.join(root, "run");
	try {
		const a = new Audit(dir, { test: true });
		a.append({ x: 1 });
		assert.throws(
			() => new Audit(dir, { test: true }, { resume: true }),
			/EEXIST/,
		);
		a.close();
		assert.equal([...readAudit(dir)].length, 1);
		const b = new Audit(dir, { test: true }, { resume: true });
		b.append({ x: 2 });
		b.close();
		const file = path.join(dir, "audit.jsonl"),
			text = fs.readFileSync(file, "utf8");
		fs.writeFileSync(file, text.slice(0, -1));
		assert.throws(() => [...readAudit(dir)], /Torn/);
		fs.writeFileSync(file, text.replace('"x":1', '"x":9'));
		assert.throws(() => [...readAudit(dir)], /Corrupt/);
	} finally {
		fs.rmSync(root, { recursive: true, force: true });
	}
});
test("complete replay, fees, orders and decisions reproduce byte-for-byte across independent runs and restart", async () => {
	const root = fs.mkdtempSync(path.join(os.tmpdir(), "trading-replay-"));
	try {
		const tape = path.join(root, "tape");
		await writeTape(tape, demoEvents(12), { synthetic: true });
		const a = await runReplay({
			tape,
			output: path.join(root, "a"),
			config: loadConfig(),
		});
		const b = await runReplay({
			tape,
			output: path.join(root, "b"),
			config: loadConfig(),
		});
		assert.deepEqual(a, b);
		assert.equal(verifyReplay(path.join(root, "a")).passed, true);
		assert.ok(a.fills > 0);
		assert.equal(
			fs.readFileSync(path.join(root, "a/audit.jsonl"), "utf8"),
			fs.readFileSync(path.join(root, "b/audit.jsonl"), "utf8"),
		);
	} finally {
		fs.rmSync(root, { recursive: true, force: true });
	}
});
test("chronological folds purge overlapping labels, embargo boundaries and leave holdout unopened", () => {
	const rows = Array.from({ length: 2000 }, (_, i) => ({
		at_ms: START + i * 300000,
		label_end_ms: START + i * 300000 + 600000,
	}));
	const design = {
		train_ms: 1450 * 300000,
		test_ms: 300 * 300000,
		embargo_ms: 900000,
		holdout_start_ms: START + 1900 * 300000,
	};
	const folds = chronologicalFolds(rows, design);
	assert.equal(folds.length, 1);
	for (const f of folds) {
		assert.ok(
			f.train.every((r) => r.label_end_ms < f.start_ms - design.embargo_ms),
		);
		assert.ok(
			f.test.every(
				(r) =>
					r.label_end_ms < f.end_ms && r.label_end_ms < design.holdout_start_ms,
			),
		);
	}
	// The small sample cannot qualify for training.
	rows.splice(0, 1000);
	const original = evaluateRows(rows, design);
	rows.at(-1).y = 1e9;
	assert.deepEqual(evaluateRows(rows, design), original);
	assert.equal(original.holdout_opened, false);
});
test("ridge training is deterministic and contains no evaluation rows", () => {
	const rows = Array.from({ length: 100 }, (_, i) => ({
		x: [i / 100, (i % 7) / 7, (i % 3) / 3],
		y: 0.1 + (0.5 * i) / 100,
	}));
	assert.deepEqual(fitRidge(rows), fitRidge(rows));
	const w = fitRidge(rows, 0.00001);
	assert.ok(Math.abs(w[1] - 0.5) < 0.001);
});

test("entry reservation includes all open orders and rate limits remain independent", () => {
	const c = loadConfig(),
		e = setup({
			risk: { ...c.risk, max_open_orders: 3, max_position_notional: "130" },
		});
	e.consume(market(START));
	e.outputs = [];
	assert.ok(e.submit(e.intent("one", qty("0.001")), true));
	assert.equal(e.submit(e.intent("two", qty("0.001")), true), null);
	assert.ok(e.outputs.at(-1).verdict.reasons.includes("position_limit"));
	const rate = setup({ risk: { ...c.risk, max_orders_per_minute: 1 } });
	enter(rate);
	rate.outputs = [];
	assert.equal(rate.submit(rate.intent("another", qty("0.001")), true), null);
	assert.ok(rate.outputs.at(-1).verdict.reasons.includes("order_rate_limit"));
});
test("an execution-price jump outside protection cancels instead of violating reserved exposure", () => {
	const e = setup();
	e.consume(market(START));
	e.consume(feature(START));
	e.consume(tick(START + 125));
	e.consume(market(START + 300, 80000));
	assert.equal(e.stats.fills, 0);
	assert.equal([...e.orders.values()][0].state, "cancelled");
});
test("missing feeds, observation counts and finalized coverage cannot be hidden behind eligible=true", () => {
	for (const corrupt of [
		(p) => {
			p.eligibility.feeds = [];
		},
		(p) => {
			p.decision.features.deltaFinalized = false;
		},
		(p) => {
			delete p.decision.features.rollingCvd.sampleCount;
		},
		(p) => {
			p.decision.features.coverage.expectedMinutes = 4;
		},
	]) {
		const e = setup(),
			p = publication(START);
		corrupt(p);
		e.consume(feature(START, p));
		const result = e.consume(tick(START + 125));
		assert.ok(result.some((r) => r.kind === "decision" && !r.eligible));
		assert.equal(e.orders.size, 0);
	}
});
test("audit metadata and UTF-8 records are protected by the same hash chain", () => {
	const root = fs.mkdtempSync(path.join(os.tmpdir(), "audit-unicode-")),
		dir = path.join(root, "run");
	try {
		const a = new Audit(dir, { test: true });
		a.append({ text: "é".repeat(70000) });
		a.close();
		assert.equal([...readAudit(dir)][0].payload.text.length, 70000);
		fs.writeFileSync(path.join(dir, "run.json"), canonical({ test: false }));
		assert.throws(() => [...readAudit(dir)], /Corrupt/);
	} finally {
		fs.rmSync(root, { recursive: true, force: true });
	}
});
test("disk write failure produces no durable acknowledgement", () => {
	const root = fs.mkdtempSync(path.join(os.tmpdir(), "audit-disk-")),
		dir = path.join(root, "run");
	const a = new Audit(dir, { test: true }),
		write = fs.writeSync;
	try {
		fs.writeSync = () => {
			const e = new Error("disk full");
			e.code = "ENOSPC";
			throw e;
		};
		assert.throws(() => a.append({ x: 1 }), /disk full/);
		assert.equal(a.sequence, 0);
	} finally {
		fs.writeSync = write;
		a.close();
		assert.equal([...readAudit(dir)].length, 0);
		fs.rmSync(root, { recursive: true, force: true });
	}
});
test("cancel-all and disable remain latched across exact decision replay", () => {
	const e = setup(),
		inputs = [
			market(START),
			feature(START),
			tick(START + 125),
			control(START + 130, "disable"),
			market(START + 400),
		];
	const outputs = inputs.flatMap((i) => e.consume(i));
	assert.equal(e.stats.fills, 0);
	assert.equal(e.disabled, true);
	const restored = setup();
	assert.equal(
		canonical(inputs.flatMap((i) => restored.consume(i))),
		canonical(outputs),
	);
	assert.equal(restored.disabled, true);
});
test("stale account snapshots cannot resolve a submission made after their timestamp", () => {
	const e = setup();
	e.consume(market(START));
	e.consume(feature(START));
	e.consume(tick(START + 125));
	e.consume({ id: "lost", type: "disconnect", available_at_ms: START + 130 });
	const snapshot = e.accountSnapshot();
	snapshot.as_of_ms = START + 1;
	snapshot.orders[0].state = "cancelled";
	assert.equal(e.reconcile(snapshot), false);
	assert.equal([...e.orders.values()][0].state, "unknown");
});

test("trained model provenance prevents applying future training knowledge to an earlier decision", () => {
	const c = loadConfig(),
		m = model("price_only", {
			training: {
				through_ms: START + 1000,
				dataset_sha256: "1".repeat(64),
				design_sha256: "2".repeat(64),
			},
		});
	const e = new Engine({ config: c, model: m, featureArtifact: featureHash() });
	e.consume(market(START));
	e.consume(feature(START));
	const output = e.consume(tick(START + 125));
	assert.ok(
		output.some((r) => r.reasons?.includes("model_training_overlaps_decision")),
	);
	assert.equal(e.orders.size, 0);
});
