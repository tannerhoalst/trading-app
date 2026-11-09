export { TIMEFRAMES, DEFAULT_TIMEFRAME } from '../../../../packages/market-features/contract.js';

export function getDefaultVisibleBars(timeframe) {
	return (
		{ '1m': 200, '5m': 150, '15m': 100, '30m': 80, '1h': 60, '4h': 40, '1d': 30 }[timeframe] || 100
	);
}

export function formatTimeframeLabel(timeframe) {
	return (
		{
			'1m': '1 Minute',
			'5m': '5 Minutes',
			'15m': '15 Minutes',
			'30m': '30 Minutes',
			'1h': '1 Hour',
			'4h': '4 Hours',
			'1d': '1 Day'
		}[timeframe] || timeframe
	);
}
