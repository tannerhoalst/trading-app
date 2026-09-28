/** Small left-facing marker for an indicator's current axis value. */
export function drawAxisValuePointer(ctx, { x, y, color }) {
	ctx.save();
	ctx.fillStyle = color;
	ctx.beginPath();
	ctx.moveTo(x, y);
	ctx.lineTo(x + 6, y - 4);
	ctx.lineTo(x + 6, y + 4);
	ctx.closePath();
	ctx.fill();
	ctx.restore();
}
