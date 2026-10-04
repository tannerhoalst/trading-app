import { resolveCandleColors } from '../../indicators/candleColors.js';

export function renderCandles(ctx, visible, panel, chart) {
	const barWidth = chart.timeScale.getBarWidth();
	const barSpacing = chart.timeScale.barSpacing || 0.5;
	const effectiveBarWidth = Math.max(1, barWidth - barSpacing);
	const wickWidth = Math.max(1, effectiveBarWidth * 0.1);
	const pixelScale = ctx.getTransform?.().a || 1;

	// Iterate through visible data
	for (let i = 0; i < visible.data.length; i++) {
		const bar = visible.data[i];
		const dataIndex = visible.fromIndex + i;

		// Get X position for this bar - this should be the center of where the candle goes
		const x = chart.timeScale.indexToX(dataIndex);
		if (x < -effectiveBarWidth || x > chart.width) continue; // Skip off-screen bars

		// Get Y positions
		const yOpen = panel.y + chart.priceScale.priceToY(bar.open);
		const yHigh = panel.y + chart.priceScale.priceToY(bar.high);
		const yLow = panel.y + chart.priceScale.priceToY(bar.low);
		const yClose = panel.y + chart.priceScale.priceToY(bar.close);

		const isPlaceholder =
			bar.isPlaceholder || (bar.volume === 0 && bar.open === bar.close && bar.high === bar.low);
		const previousBar = chart.dataSeries.bars[dataIndex - 1] ?? null;
		const colors = resolveCandleColors(bar, previousBar, chart.candleColorMode);
		const candleColor = colors.body;
		const wickColor = colors.wick;
		const outlineWidth = colors.wickWidth ? colors.wickWidth / pixelScale : 1;

		// For placeholder candles, just draw a thin line at the close price
		if (isPlaceholder) {
			ctx.strokeStyle = '#333333';
			ctx.lineWidth = 1;
			ctx.beginPath();
			ctx.moveTo(x - effectiveBarWidth / 2, yClose);
			ctx.lineTo(x + effectiveBarWidth / 2, yClose);
			ctx.stroke();
		} else {
			// Draw normal candle
			// Draw wick
			ctx.strokeStyle = wickColor;
			ctx.lineWidth = colors.wickWidth ? outlineWidth : wickWidth;
			ctx.beginPath();
			ctx.moveTo(x, yHigh);
			ctx.lineTo(x, yLow);
			ctx.stroke();

			if (bar.open === bar.close) {
				ctx.strokeStyle = candleColor;
				ctx.lineWidth = outlineWidth;
				ctx.beginPath();
				ctx.moveTo(x - effectiveBarWidth / 2, yClose);
				ctx.lineTo(x + effectiveBarWidth / 2, yClose);
				ctx.stroke();
				continue;
			}

			// Draw body
			const bodyTop = Math.min(yOpen, yClose);
			const bodyHeight = Math.max(1, Math.abs(yClose - yOpen));

			// Opaque black hides the wick inside a hollow body on the black chart.
			ctx.fillStyle = colors.hollow ? '#000000' : candleColor;
			ctx.fillRect(x - effectiveBarWidth / 2, bodyTop, effectiveBarWidth, bodyHeight);

			// Draw body border for better visibility
			if (colors.hollow || effectiveBarWidth > 2) {
				ctx.strokeStyle = candleColor;
				ctx.lineWidth = outlineWidth;
				ctx.strokeRect(x - effectiveBarWidth / 2, bodyTop, effectiveBarWidth, bodyHeight);
			}
		}
	}
}
