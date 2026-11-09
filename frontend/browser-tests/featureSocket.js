// Exchange fixtures are converted to server publications in the Node test process.
// No numerical feature engine is injected into, or executed by, the browser.
import { encodeChartBar, CHART_BAR_ENCODING } from '../../packages/market-features/wire.js';
import { chartFeatures } from '../../packages/market-features/chart.js';

export function featureSocket(socket) {
	const rows = new Map(),
		live = new Map();
	let subscription = null,
		revision = 0;
	const symbol = new URL(socket.url()).searchParams.get('symbol');
	const publish = () => {
		if (!subscription || !rows.size) return;
		const last = Math.max(...rows.keys()) * 1000;
		const snapshot = {
			schema_version: 2,
			feature_schema_version: 2,
			symbol,
			as_of_ms: last + 30_000,
			through_sequence: revision + 1,
			journal_hash: 'fixture',
			rows: [...rows.values()]
		};
		const features = chartFeatures(snapshot, subscription.timeframe);
		socket.send(
			JSON.stringify({
				type: 'feature_snapshot',
				schema_version: 18,
				feature_schema_version: 2,
				feature_stream_schema: 2,
				symbol,
				subscription_id: subscription.subscription_id,
				feature_artifact_sha256: 'fixture',
				publisher_epoch: 'fixture',
				revision: ++revision,
				computed_at_ms: snapshot.as_of_ms,
				...features,
				bar_encoding: CHART_BAR_ENCODING,
				bars: features.bars.map(encodeChartBar)
			})
		);
	};
	socket.onMessage((raw) => {
		subscription = JSON.parse(String(raw));
		publish();
	});
	return {
		url: () => socket.url(),
		close: (...args) => socket.close(...args),
		send(raw) {
			const message = JSON.parse(String(raw));
			if (message.type === 'historical') {
				for (const input of message.data) {
					const time = input.candle_open_time / 1000;
					const row = { ...input, candle_open_time: time, derivatives: input.funding };
					const patch = live.get(time);
					if (patch) {
						if (patch.candle && (patch.candleRevision ?? 0) >= (input.revisions?.candle ?? 0))
							row.candle = patch.candle;
						if (patch.trade_delta && (patch.tradeRevision ?? 0) >= (input.revisions?.trades ?? 0))
							row.trade_delta = patch.trade_delta;
						if (patch.derivatives) row.derivatives = patch.derivatives;
					}
					rows.set(time, row);
				}
				publish();
				return;
			}
			if (['candle', 'cvd', 'oi', 'funding'].includes(message.type)) {
				const time = message.time / 1000;
				const row = { ...rows.get(time), candle_open_time: time };
				const patch = live.get(time) ?? {};
				if (message.type === 'candle' && (message.revision ?? 0) >= (row.revisions?.candle ?? 0)) {
					const { open, high, low, close, volume } = message;
					row.candle = patch.candle = { open, high, low, close, volume };
					patch.candleRevision = message.revision ?? 0;
				}
				if (message.type === 'cvd' && (message.revision ?? 0) >= (row.revisions?.trades ?? 0)) {
					row.trade_delta = patch.trade_delta = message.trade_delta;
					patch.tradeRevision = message.revision ?? 0;
				}
				if (message.type === 'oi') {
					row.open_interest = message.value;
					row.open_interest_ohlc = message.ohlc;
				}
				if (message.type === 'funding') row.derivatives = patch.derivatives = message;
				live.set(time, patch);
				if (row.candle) rows.set(time, row);
				publish();
				return;
			}
			socket.send(raw);
		}
	};
}
