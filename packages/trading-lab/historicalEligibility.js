import {
	BOOK_PROFILE,
	ARCHIVE_MODE,
	featureSchemas,
	vector,
} from "./models.js";
import { FULL_TRADE_MASK } from "../market-features/contract.js";
import { decisionSchedule, firstDecision } from "./schedule.js";

// Only the offline exporter opts into this policy. Live and local receipt replay
// continue to require durable publication and independently verified feed health.
export function archiveEligibility(p, profile = BOOK_PROFILE) {
	const reasons = [];
	const f = p.decision?.features;
	const slot = p.input_cutoff_ms;
	const barTime =
		slot - decisionSchedule.offset_ms - decisionSchedule.interval_ms;
	if (
		profile !== BOOK_PROFILE ||
		p.availability_mode !== ARCHIVE_MODE ||
		p.symbol !== "BTCUSDT" ||
		p.timeframe !== "5m" ||
		!Number.isSafeInteger(slot) ||
		firstDecision(slot) !== slot ||
		!/^[a-f0-9]{64}$/.test(p.archive_minutes_sha256 ?? "")
	)
		throw new Error("Invalid historical decision contract");
	if (!f || f.time !== barTime)
		return { eligible: false, reasons: ["missing_closed_candle"] };
	if (
		!f.closed ||
		!f.priceVerified ||
		!f.coverage?.priceComplete ||
		f.coverage.observedMinutes !== 5
	)
		reasons.push("incomplete_price");
	if (!f.coverage?.fundingComplete) reasons.push("incomplete_funding");
	if (!f.coverage?.openInterestComplete)
		reasons.push("incomplete_open_interest");
	if (
		!f.deltaComplete ||
		!f.deltaFinalized ||
		f.tradeCoverageMask !== FULL_TRADE_MASK
	)
		reasons.push("incomplete_trade_sources");
	if (
		p.archive_contiguous_bars < 1440 ||
		!Number.isSafeInteger(p.archive_contiguous_bars)
	)
		reasons.push("incomplete_price_window");
	for (const [i, value] of vector(p, profile).entries())
		if (value === null)
			reasons.push("missing_feature:" + featureSchemas[profile][i]);
	return { eligible: reasons.length === 0, reasons };
}
