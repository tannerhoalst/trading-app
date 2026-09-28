/** The price axis and indicator axes share one full-height chevron label. */
export function drawAxisValueLabel(
	ctx,
	{
		x,
		y,
		width,
		height = 20,
		targetY = y + height / 2,
		text,
		color,
		textColor = '#ffffff',
		fontSize = 11,
		fontFamily = 'monospace'
	}
) {
	const pointerWidth = 6;
	// Keep displaced labels' pointers inside the label instead of stretching into adjacent labels.
	const inset = Math.min(4, height / 2);
	const pointerY = Math.max(y + inset, Math.min(y + height - inset, targetY));
	ctx.save();
	ctx.fillStyle = color;
	ctx.beginPath();
	ctx.moveTo(x + pointerWidth, y);
	ctx.lineTo(x + width, y);
	ctx.lineTo(x + width, y + height);
	ctx.lineTo(x + pointerWidth, y + height);
	ctx.lineTo(x, pointerY);
	ctx.closePath();
	ctx.fill();
	ctx.fillStyle = textColor;
	ctx.font = `bold ${fontSize}px ${fontFamily}`;
	ctx.textAlign = 'center';
	ctx.textBaseline = 'middle';
	ctx.fillText(text, x + (width + pointerWidth) / 2, y + height / 2);
	ctx.restore();
}
