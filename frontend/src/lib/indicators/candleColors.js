/** Filled monochrome candles with matching bodies and wicks. */
export function resolveCandleColors(bar) {
	const direction = Number(bar?.close) - Number(bar?.open);
	const color = direction < 0 ? '#808080' : '#ffffff';
	return {
		body: color,
		wick: color,
		wickWidth: 1,
		hollow: false,
		state: direction > 0 ? 'neutral_up' : direction < 0 ? 'neutral_down' : 'neutral_flat'
	};
}
