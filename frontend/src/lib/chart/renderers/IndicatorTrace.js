export function renderIndicatorTrace(
	indicator,
	ctx,
	x,
	y,
	width,
	height,
	visible,
	readValue,
	color,
	separateForming = false
) {
	ctx.save();
	ctx.beginPath();
	ctx.rect(x, y, width, height);
	ctx.clip();
	ctx.strokeStyle = color;
	// One physical pixel, including on high-DPI displays.
	ctx.lineWidth = 1 / (ctx.getTransform?.().a || 1);
	ctx.setLineDash([]);
	ctx.beginPath();
	let connected = false;
	for (let index = 0; index < visible.data.length; index++) {
		const value = readValue(visible.data[index]);
		const pointX = indicator.timeScale.indexToX((visible.fromIndex ?? 0) + index);
		if (!Number.isFinite(value) || !Number.isFinite(pointX)) {
			connected = false;
			continue;
		}
		const bar = visible.data[index];
		if (index && bar.time - visible.data[index - 1].time > indicator.intervalMs) connected = false;
		const pointY = indicator.valueToPaneY(value, y, height);
		if (separateForming && bar.closed === false) {
			// A running total is not yet comparable to a full candle. Draw it at its true value.
			ctx.moveTo(pointX - 2, pointY);
			ctx.lineTo(pointX + 2, pointY);
			connected = false;
			continue;
		}
		if (connected) ctx.lineTo(pointX, pointY);
		else {
			// Keep a single available candle visible before a second point arrives.
			ctx.moveTo(pointX - ctx.lineWidth / 2, pointY);
			ctx.lineTo(pointX + ctx.lineWidth / 2, pointY);
		}
		connected = true;
	}
	ctx.stroke();
	ctx.restore();
}
