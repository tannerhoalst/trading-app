import { EventIndex } from "./eventIndex.js";
import { orderTiming, executableQuote } from "./orderTiming.js";
import { vector, featureSchemas } from "./models.js";
import { bindDecision } from "../market-features/index.js";
import {
	REQUIRED_FEEDS,
	FULL_TRADE_MASK,
	WINDOW_POLICY,
	TIMEFRAMES,
} from "../market-features/contract.js";
import { Ledger } from "./ledger.js";
import { Risk, active } from "./risk.js";
import {
	abs,
	sign,
	min,
	qty,
	price,
	decimal,
	notional,
	fee,
	format,
	ceilDiv,
	integer,
	BPS,
	BASE,
} from "./fixed.js";
import { canonical, hash, freeze } from "./canonical.js";
import { validateConfig } from "./config.js";

export function validateMarket(e, config) {
	integer(e.exchange_at_ms, "exchange time");
	if (
		e.symbol !== config.symbol ||
		e.venue !== config.venue ||
		e.exchange_at_ms > e.available_at_ms
	)
		throw new Error("Invalid market identity/time");
	for (const [key, ascending] of [
		["bids", false],
		["asks", true],
	]) {
		if (!Array.isArray(e[key]) || !e[key].length || e[key].length > 100)
			throw new Error("Invalid execution depth");
		let previous = null;
		for (const level of e[key]) {
			if (!Array.isArray(level) || level.length !== 2)
				throw new Error("Invalid level");
			const p = price(level[0]),
				q = qty(level[1]);
			if (
				p <= 0n ||
				q < 0n ||
				p % price(config.price_tick) ||
				q % qty(config.quantity_step)
			)
				throw new Error("Invalid depth precision");
			if (previous !== null && (ascending ? p <= previous : p >= previous))
				throw new Error("Unordered depth");
			previous = p;
		}
	}
	if (price(e.bids[0][0]) >= price(e.asks[0][0]))
		throw new Error("Crossed execution market");
}
export function validatePublication(p, symbol, artifact, at, previousSequence) {
	if (
		p?.symbol !== symbol ||
		p.feature_schema_version !== 2 ||
		p.schema_version !== 2 ||
		p.feature_artifact_sha256 !== artifact ||
		!Number.isSafeInteger(p.published_at_ms) ||
		p.published_at_ms > at ||
		!Number.isSafeInteger(p.through_sequence) ||
		p.through_sequence < previousSequence
	)
		throw new Error("Incompatible feature publication");
}
export function publicationEligibility(
	publication,
	now,
	maxAge = 3000,
	profile = "legacy",
) {
	if (publication.availability_mode)
		return { eligible: false, reasons: ["live_receipts_required"] };
	const priceOnly = profile === "ohlc";
	if (priceOnly)
		publication = {
			...publication,
			eligibility: publication.eligibility?.price_only,
		};
	const requiredFeeds = priceOnly ? ["binance:perpetual"] : REQUIRED_FEEDS;
	let eligible = true,
		reasons = [];
	try {
		bindDecision(publication, now);
	} catch (error) {
		eligible = false;
		reasons = [error.message, ...(publication.eligibility?.reasons ?? [])];
	}
	const f = publication.decision?.features,
		feeds = publication.eligibility?.feeds;
	const keys = new Set(
		Array.isArray(feeds) ? feeds.map((feed) => feed.key) : [],
	);
	if (
		canonical(publication.window_policy ?? null) !== canonical(WINDOW_POLICY) ||
		!requiredFeeds.every((key) => keys.has(key)) ||
		keys.size !== requiredFeeds.length ||
		feeds?.length !== requiredFeeds.length ||
		!f?.closed ||
		f.coverage?.priceComplete !== true ||
		!Number.isSafeInteger(f.time) ||
		(priceOnly &&
			(publication.eligibility?.policy !== "binance-ohlc-v1" ||
				f.priceVerified !== true)) ||
		(!priceOnly &&
			(!f.deltaComplete ||
				!f.deltaFinalized ||
				f.tradeCoverageMask !== FULL_TRADE_MASK ||
				f.coverage.openInterestComplete !== true ||
				f.coverage.fundingComplete !== true)) ||
		f.coverage.observedMinutes !== f.coverage.expectedMinutes ||
		f.coverage.expectedMinutes !== TIMEFRAMES[publication.timeframe] / 60 ||
		!TIMEFRAMES[publication.timeframe] ||
		f.time + TIMEFRAMES[publication.timeframe] * 1000 >
			publication.input_cutoff_ms ||
		(!priceOnly &&
			(f.rollingBands?.partial !== false ||
				f.rollingCvd?.partial !== false ||
				!Number.isSafeInteger(f.rollingBands.sampleCount) ||
				f.rollingBands.sampleCount < 1440 ||
				!Number.isSafeInteger(f.rollingCvd.sampleCount) ||
				f.rollingCvd.sampleCount < 1440)) ||
		publication.durable_available_at_ms > publication.input_cutoff_ms
	) {
		eligible = false;
		reasons.push("incomplete_feature_contract");
	}
	if (now - publication.published_at_ms > maxAge) {
		eligible = false;
		reasons.push("publication_age_limit");
	}
	if (eligible) {
		const x = vector(publication, profile);
		for (const [i, value] of x.entries())
			if (value === null)
				reasons.push("missing_feature:" + featureSchemas[profile][i]);
		eligible = reasons.length === 0;
	}
	return { eligible, reasons };
}
export class Engine {
	constructor({ config, model, featureArtifact, runId = "research" }) {
		this.config = validateConfig(config);
		this.model = model;
		this.featureArtifact = featureArtifact;
		this.runId = runId;
		this.ledger = new Ledger(config.initial_cash);
		this.risk = new Risk(this.config);
		this.orders = new Map();
		this.market = null;
		this.now = 0;
		this.index = 0;
		this.events = new EventIndex();
		this.queue = [];
		this.actionSequence = 0;
		this.outputs = [];
		this.disabled = false;
		this.seenBars = new Set();
		this.reconcileSequence = -1;
		this.reconcileHash = null;
		this.featureSequence = 0;
		this.flattenRequested = false;
		this.nextFlattenAttempt = 0;
		this.accountBoundary = 0;
		this.stats = {
			decisions: 0,
			eligible: 0,
			blocked: 0,
			orders: 0,
			fills: 0,
			rejections: 0,
			turnover: 0n,
			max_drawdown: 0n,
			peak: this.ledger.initial,
		};
	}
	emit(kind, details = {}) {
		if (
			[
				"order_submit",
				"fill",
				"funding",
				"order_unknown",
				"cancel_requested",
				"order_cancelled",
				"order_expired",
				"order_ack",
			].includes(kind)
		)
			this.accountBoundary = this.now;
		this.outputs.push({ kind, at_ms: this.now, ...details });
	}
	schedule(at, kind, data) {
		this.queue.push({ at, kind, data, sequence: ++this.actionSequence });
		this.queue.sort((a, b) => a.at - b.at || a.sequence - b.sequence);
	}
	drain(until) {
		while (this.queue[0]?.at <= until) {
			const action = this.queue.shift();
			this.now = this.config.mode === "shadow" ? until : action.at;
			if (action.kind === "decision") this.decide(action.data);
			if (action.kind === "ack") {
				const o = this.orders.get(action.data);
				if (o.state === "pending_ack") {
					o.state = "acknowledged";
					this.emit("order_ack", { order_id: o.id });
				}
			}
			if (action.kind === "cancel") {
				const o = this.orders.get(action.data);
				if (active(o) && o.state !== "unknown") {
					o.state = "cancelled";
					o.cancel_effective_ms = this.now;
					this.emit("order_cancelled", { order_id: o.id });
				}
			}
			if (action.kind === "expire") {
				const o = this.orders.get(action.data);
				if (active(o) && o.state !== "unknown") {
					o.state = "expired";
					this.emit("order_expired", { order_id: o.id });
				}
			}
			if (action.kind === "flatten") this.flatten();
		}
		this.now = until;
	}
	consume(input) {
		const event = structuredClone(input);
		integer(event.available_at_ms, "availability");
		if (!event.id || typeof event.id !== "string" || event.id.length > 200)
			throw new Error("Missing event identity");
		const digest = hash(event);
		const previous = this.events.get(event.id);
		if (previous !== undefined) {
			if (previous !== digest) throw new Error("Conflicting event identity");
			return [];
		}
		if (event.available_at_ms < this.now)
			throw new Error("Availability clock regressed");
		this.outputs = [];
		this.drain(event.available_at_ms);
		this.index++;
		this.events.set(event.id, digest);
		switch (event.type) {
			case "market":
				this.onMarket(event);
				break;
			case "feature": {
				const p = event.publication;
				validatePublication(
					p,
					this.config.symbol,
					this.featureArtifact,
					this.now,
					this.featureSequence,
				);
				this.featureSequence = p.through_sequence;
				if (this.config.mode !== "observe")
					this.schedule(
						this.now + this.config.decision_latency_ms,
						"decision",
						freeze(p),
					);
				break;
			}
			case "funding":
				if (event.effective_at_ms !== this.now)
					throw new Error("Late funding requires accounting reconciliation");
				this.ledger.settle(event);
				this.emit("funding", {
					settlement_id: event.id,
					ledger: this.ledger.snapshot(),
				});
				break;
			case "control":
				this.control(event.action, event.reason ?? "operator");
				break;
			case "disconnect":
				this.market = null;
				this.risk.cooldownUntil =
					this.now + this.config.risk.reconnect_cooldown_ms;
				this.emit("disconnect");
				for (const o of this.orders.values())
					if (active(o)) {
						o.state = "unknown";
						this.emit("order_unknown", { order_id: o.id });
					}
				break;
			case "reconcile":
				this.reconcile(event.snapshot);
				break;
			case "clock":
				break;
			default:
				throw new Error("Unsupported replay event");
		}
		const breach = this.risk.observe(this.now, this.ledger);
		if (breach)
			for (const o of this.orders.values())
				if (active(o) && !o.reduce_only && o.state !== "unknown")
					this.cancel(o.id);
		const equity = this.ledger.equity();
		this.stats.peak = equity > this.stats.peak ? equity : this.stats.peak;
		if (equity <= 0n)
			throw new Error(
				"Insolvency requires a venue liquidation model; experiment invalid",
			);
		this.stats.max_drawdown =
			this.stats.max_drawdown > this.stats.peak - equity
				? this.stats.max_drawdown
				: this.stats.peak - equity;
		return structuredClone(this.outputs);
	}
	decide(publication) {
		this.stats.decisions++;
		let { eligible, reasons } = publicationEligibility(
			publication,
			this.now,
			this.config.risk.max_publication_age_ms,
			this.model.artifact.profile,
		);
		if (
			this.model.artifact.training &&
			publication.input_cutoff_ms <= this.model.artifact.training.through_ms
		) {
			eligible = false;
			reasons.push("model_training_overlaps_decision");
		}
		if (!eligible) {
			this.stats.blocked++;
			this.emit("decision", {
				eligible: false,
				reasons,
				publication,
				model_id: this.model.id,
				risk_version: this.risk.version,
			});
			return;
		}
		const bar = publication.decision?.features?.time;
		if (!Number.isSafeInteger(bar)) throw new Error("Missing decision candle");
		const key = `${publication.timeframe}:${bar}`;
		if (this.seenBars.has(key)) {
			this.emit("decision_skipped", {
				reason: "candle_already_decided",
				candle: bar,
			});
			return;
		}
		this.seenBars.add(key);
		this.stats.eligible++;
		const forecast = this.model.predict(publication);
		if (
			!Number.isFinite(forecast.score) ||
			![-1, 0, 1].includes(forecast.target)
		)
			throw new Error("Invalid model output");
		const desired = BigInt(forecast.target) * qty(this.config.target_quantity),
			position = this.ledger.position;
		let difference = desired - position;
		const reducing =
			position !== 0n &&
			(desired === 0n ||
				sign(desired) !== sign(position) ||
				abs(desired) < abs(position));
		if (reducing)
			difference = -sign(position) * min(abs(position), abs(difference));
		this.emit("decision", {
			eligible: true,
			publication,
			decision_time_ms: this.now,
			forecast,
			risk_version: this.risk.version,
		});
		if (!difference) return;
		if (!reducing && this.model.artifact.entry_rule && this.market) {
			const market = this.market;
			const logSpread = Math.log(
				Number(market.asks[0][0]) / Number(market.bids[0][0]),
			);
			const roundTrip =
				(2 * (this.config.taker_fee_bps + this.config.impact_bps)) / 10000 +
				logSpread;
			const hurdle = Math.max(this.model.artifact.threshold, roundTrip);
			const clears = Math.abs(forecast.score) > hurdle;
			this.emit("entry_cost_check", {
				rule: this.model.artifact.entry_rule,
				quote_id: market.id,
				forecast: forecast.score,
				log_spread: logSpread,
				required_log_return: hurdle,
				clears,
			});
			if (!clears) return;
		}
		// The ordinary risk check rejects entries without a fresh executable quote.
		const intent = this.intent(
			hash([this.runId, this.model.id, key, this.now]),
			difference,
			reducing,
		);
		this.submit(intent, true);
	}
	intent(id, signed, reduce_only = false) {
		return {
			id,
			venue: this.config.venue,
			account: this.config.account,
			symbol: this.config.symbol,
			type: "market_ioc",
			side: signed > 0n ? "buy" : "sell",
			quantity: format(abs(signed), 8),
			reduce_only,
		};
	}
	submit(intent, eligible = false) {
		if (this.orders.has(intent.id)) {
			if (canonical(this.orders.get(intent.id).intent) !== canonical(intent))
				throw new Error("Conflicting client order identity");
			return this.orders.get(intent.id);
		}
		const verdict = this.risk.check(intent, {
			now: this.now,
			market: this.market,
			ledger: this.ledger,
			orders: this.orders,
			eligible,
		});
		if (this.disabled) {
			verdict.approved = false;
			verdict.reasons.push("trading_disabled");
		}
		this.emit("risk", { intent, verdict });
		if (!verdict.approved) {
			this.stats.rejections++;
			return null;
		}
		// Shadow logs hypothetical intents; it never submits them to even the paper exchange.
		if (this.config.mode !== "paper") {
			this.emit("shadow_intent", { intent });
			return null;
		}
		const p = price(
			intent.side === "buy" ? this.market.asks[0][0] : this.market.bids[0][0],
		);
		const o = {
			...intent,
			intent: structuredClone(intent),
			state: "pending_ack",
			remaining: qty(intent.quantity),
			filled: 0n,
			...orderTiming(
				this.now,
				this.config.transport_latency_ms,
				this.config.ack_latency_ms,
				this.config.order_ttl_ms,
			),
			created_index: this.index,
			reference_price: p,
			reserve_price: p + fee(p, BigInt(this.config.risk.max_slippage_bps)),
			cancel_effective_ms: null,
		};
		this.orders.set(o.id, o);
		this.risk.submissions.push(this.now);
		this.stats.orders++;
		this.emit("order_submit", { intent, arrival_ms: o.arrival_ms });
		this.schedule(o.arrival_ms + this.config.ack_latency_ms, "ack", o.id);
		this.schedule(o.expires_ms, "expire", o.id);
		return o;
	}
	onMarket(e) {
		validateMarket(e, this.config);
		// An out-of-order exchange observation cannot replace current execution liquidity.
		if (this.market && e.exchange_at_ms < this.market.exchange_at_ms) {
			this.emit("old_market_ignored", { event_id: e.id });
			return;
		}
		this.market = e;
		this.ledger.mark = (price(e.bids[0][0]) + price(e.asks[0][0])) / 2n;
		this.risk.observe(this.now, this.ledger);
		const depth = {};
		for (const key of ["bids", "asks"])
			depth[key] = e[key].map(([p, q]) => [
				price(p),
				(qty(q) * BigInt(this.config.participation_bps)) / BPS,
			]);
		for (const o of this.orders.values()) {
			if (
				!["acknowledged", "partially_filled", "cancel_pending"].includes(
					o.state,
				) ||
				this.index <= o.created_index ||
				!executableQuote(e, o, this.config.risk.max_market_age_ms)
			)
				continue;
			if (this.disabled || (this.risk.halted && !o.reduce_only)) {
				this.cancel(o.id);
				continue;
			}
			const levels = depth[o.side === "buy" ? "asks" : "bids"];
			for (const level of levels) {
				if (!o.remaining) break;
				let quantity = min(o.remaining, level[1]);
				if (o.reduce_only)
					quantity =
						sign(this.ledger.position) === (o.side === "buy" ? -1n : 1n)
							? min(quantity, abs(this.ledger.position))
							: 0n;
				quantity =
					(quantity / qty(this.config.quantity_step)) *
					qty(this.config.quantity_step);
				if (!quantity) continue;
				const tick = price(this.config.price_tick),
					impact = fee(level[0], BigInt(this.config.impact_bps));
				const p =
					o.side === "buy"
						? ceilDiv(level[0] + impact, tick) * tick
						: ((level[0] - impact) / tick) * tick;
				if (
					p <= 0n ||
					abs(p - o.reference_price) * BPS >
						o.reference_price * BigInt(this.config.risk.max_slippage_bps)
				)
					break;
				const fill = {
					id: hash([o.id, e.id, format(level[0]), format(o.filled, 8)]),
					order_id: o.id,
					side: o.side,
					quantity: format(quantity, 8),
					price: format(p),
					fee: format(
						fee(notional(p, quantity), BigInt(this.config.taker_fee_bps)),
					),
					exchange_at_ms: e.exchange_at_ms,
					received_at_ms: this.now,
				};
				this.ledger.applyFill(fill);
				level[1] -= quantity;
				o.remaining -= quantity;
				o.filled += quantity;
				o.state = o.remaining ? "partially_filled" : "filled";
				this.stats.fills++;
				this.stats.turnover += notional(p, quantity);
				this.emit("fill", { fill, ledger: this.ledger.snapshot() });
			}
			if (o.remaining) {
				o.state = "cancelled";
				o.cancel_effective_ms = this.now;
				this.emit("order_cancelled", {
					order_id: o.id,
					reason: "ioc_remainder",
				});
			}
		}
		this.emit("mark", { event_id: e.id, ledger: this.ledger.snapshot() });
		if (
			this.flattenRequested &&
			this.ledger.position &&
			this.now >= this.nextFlattenAttempt &&
			![...this.orders.values()].some(active)
		)
			this.flatten();
	}
	cancel(id) {
		const o = this.orders.get(id);
		if (!o || !active(o) || ["cancel_pending", "unknown"].includes(o.state))
			return;
		// Pending acknowledgement cannot fill; cancel_pending retains its acknowledgement boundary.
		o.state = "cancel_pending";
		this.schedule(this.now + this.config.cancel_latency_ms, "cancel", id);
		this.emit("cancel_requested", { order_id: id });
	}
	control(action, reason) {
		if (!["halt_entries", "cancel_all", "flatten", "disable"].includes(action))
			throw new Error("Unknown control; automatic reset is prohibited");
		this.risk.halted ??= reason;
		if (action === "disable") this.disabled = true;
		if (action !== "halt_entries")
			for (const o of this.orders.values()) this.cancel(o.id);
		if (action === "flatten") {
			this.flattenRequested = true;
			this.schedule(
				this.now + this.config.cancel_latency_ms + 1,
				"flatten",
				null,
			);
		}
		this.emit("control", { action, reason });
	}
	flatten() {
		if (!this.ledger.position) return;
		this.nextFlattenAttempt = this.now + 1000;
		let size = abs(this.ledger.position);
		if (this.market) {
			const p = price(
				this.ledger.position > 0n
					? this.market.bids[0][0]
					: this.market.asks[0][0],
			);
			const reserve = p + fee(p, BigInt(this.config.risk.max_slippage_bps)),
				step = qty(this.config.quantity_step);
			size =
				(min(
					size,
					(decimal(this.config.risk.max_order_notional) * BASE) / reserve,
				) /
					step) *
				step;
		}
		if (size)
			this.submit(
				this.intent(
					hash([this.runId, "flatten", this.now]),
					-sign(this.ledger.position) * size,
					true,
				),
				false,
			);
	}
	accountSnapshot() {
		return {
			as_of_ms: this.now,
			sequence: this.reconcileSequence + 1,
			cash: format(this.ledger.cash),
			position: format(this.ledger.position, 8),
			orders: [...this.orders.values()].map((o) => ({
				id: o.id,
				state: o.state,
				filled: format(o.filled, 8),
			})),
		};
	}
	reconcile(snapshot) {
		integer(snapshot?.sequence, "account sequence");
		integer(snapshot?.as_of_ms, "account time");
		const digest = hash(snapshot);
		if (
			snapshot.sequence === this.reconcileSequence &&
			digest === this.reconcileHash
		)
			return;
		const fail = (reason) => {
			this.risk.halted = "reconciliation_failure";
			this.emit("reconciliation_failed", { reason });
			return false;
		};
		if (
			snapshot.sequence <= this.reconcileSequence ||
			snapshot.as_of_ms > this.now ||
			snapshot.as_of_ms < this.accountBoundary ||
			this.now - snapshot.as_of_ms > this.config.risk.max_market_age_ms
		)
			return fail("stale_account");
		if (
			decimal(snapshot.cash) !== this.ledger.cash ||
			qty(snapshot.position) !== this.ledger.position
		)
			return fail("account_mismatch");
		if (!Array.isArray(snapshot.orders)) return fail("missing_order_state");
		const remote = new Map(snapshot.orders.map((o) => [o.id, o]));
		if (
			remote.size !== snapshot.orders.length ||
			[...remote.keys()].some((id) => !this.orders.has(id))
		)
			return fail("unrecognized_order");
		for (const o of this.orders.values()) {
			const r = remote.get(o.id);
			if (
				!r ||
				qty(r.filled) !== o.filled ||
				![
					"pending_ack",
					"acknowledged",
					"partially_filled",
					"cancel_pending",
					"filled",
					"cancelled",
					"expired",
					"rejected",
				].includes(r.state)
			)
				return fail("unresolved_order");
			if (o.state !== "unknown" && r.state !== o.state)
				return fail("order_state_mismatch");
			if (r.state === "filled" && o.remaining !== 0n)
				return fail("missing_fill");
			if (
				["pending_ack", "acknowledged", "rejected"].includes(r.state) &&
				o.filled !== 0n
			)
				return fail("invalid_filled_state");
			if (r.state === "partially_filled" && (!o.filled || !o.remaining))
				return fail("invalid_partial_state");
		}
		for (const o of this.orders.values())
			if (o.state === "unknown") o.state = remote.get(o.id).state;
		this.reconcileSequence = snapshot.sequence;
		this.reconcileHash = digest;
		this.emit("reconciled", { snapshot });
		return true;
	}
	report() {
		const equity = this.ledger.equity();
		return {
			schema_version: 1,
			mode: this.config.mode,
			model: this.model.artifact,
			risk_version: this.risk.version,
			...Object.fromEntries(
				Object.entries(this.stats).map(([k, v]) => [
					k,
					typeof v === "bigint" ? format(v) : v,
				]),
			),
			net_pnl: format(equity - this.ledger.initial),
			gross_pnl: format(
				equity - this.ledger.initial + this.ledger.fees - this.ledger.funding,
			),
			ledger: this.ledger.snapshot(),
			halted: this.risk.halted,
			disabled: this.disabled,
			unresolved_orders: [...this.orders.values()]
				.filter(active)
				.map((o) => o.id),
			pending_actions: this.queue.length,
			final_market_age_ms: this.market
				? this.now - this.market.exchange_at_ms
				: null,
			flatten_requested: this.flattenRequested,
			flatten_remaining: format(
				this.flattenRequested ? this.ledger.position : 0n,
				8,
			),
			autonomous_execution_enabled: false,
			assumptions: this.config.assumptions,
		};
	}
}
