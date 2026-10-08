import { imbalanceOpacity } from '../../indicators/rollingCvd.js';
import { CVD_BACKGROUND_STYLE } from '../../shared/indicatorPalette.js';

// Composite the score onto the pane's black background before interpolation. Opaque
// stops avoid browser alpha interpolation changing the intended score brightness.
function scoreColor(score) {
	const color = score > 0 ? CVD_BACKGROUND_STYLE.positiveColor : CVD_BACKGROUND_STYLE.negativeColor;
	const strength = imbalanceOpacity(score);
	const rgb = [1, 3, 5].map(
		(offset) => Number.parseInt(color.slice(offset, offset + 2), 16) * strength
	);
	return `rgb(${rgb.join(', ')})`;
}

/** Interpolate scores between candle centers without smoothing the underlying CVD. */
export function renderCvdBackground(ctx, results, timeScale, visible, y, height) {
	if (!visible.data.length) return;
	const halfBar = timeScale.getBarTotalWidth() / 2;
	// Include neighbors outside the viewport so panning never changes the blend.
	const from = Math.max(0, (visible.fromIndex ?? 0) - 1);
	const to = Math.min(results.length, (visible.fromIndex ?? 0) + visible.data.length + 1);
	let run = [];
	const drawRun = () => {
		if (!run.length) return;
		const left = run[0].x - halfBar;
		const right = run.at(-1).x + halfBar;
		const gradient = ctx.createLinearGradient(left, 0, right, 0);
		const addStop = (x, score) =>
			gradient.addColorStop((x - left) / (right - left), scoreColor(score));
		addStop(left, run[0].score);
		for (let i = 0; i < run.length; i++) {
			const point = run[i];
			const previous = run[i - 1];
			if (previous && previous.score * point.score < 0) {
				// Interpolating the signed score crosses neutral black, never purple.
				const fraction = -previous.score / (point.score - previous.score);
				addStop(previous.x + fraction * (point.x - previous.x), 0);
			}
			addStop(point.x, point.score);
		}
		addStop(right, run.at(-1).score);
		ctx.fillStyle = gradient;
		ctx.fillRect(left, y, right - left, height);
		run = [];
	};
	for (let index = from; index < to; index++) {
		const score = results[index]?.score;
		const x = timeScale.indexToX(index);
		if (!Number.isFinite(score) || !Number.isFinite(x)) {
			drawRun();
			continue;
		}
		run.push({ x, score });
	}
	drawRun();
}
