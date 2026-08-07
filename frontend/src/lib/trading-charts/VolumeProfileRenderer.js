/**
 * Quiet right-edge volume-at-price overlay for the loaded BTCUSDT perpetual chart session.
 */
export class VolumeProfileRenderer {
	constructor(options = {}) {
		this.maxWidth = options.maxWidth ?? 220;
		this.widthRatio = options.widthRatio ?? 0.18;
		this.profile = null;
	}

	setProfile(profile) {
		this.profile = profile?.bins?.length ? profile : null;
	}

	render(ctx, panel, plotWidth, priceScale) {
		const profile = this.profile;
		if (!profile?.bins?.length || plotWidth <= 0) return;

		const visibleBins = profile.bins.filter(
			(bin) => bin.price >= priceScale.minValue && bin.price <= priceScale.maxValue
		);
		if (visibleBins.length === 0) return;

		const maximumVolume = Math.max(...visibleBins.map((bin) => bin.quoteVolume));
		if (!Number.isFinite(maximumVolume) || maximumVolume <= 0) return;

		const profileWidth = Math.min(this.maxWidth, plotWidth * this.widthRatio);
		const right = plotWidth;
		const halfBin = profile.binSize / 2;

		ctx.save();
		ctx.beginPath();
		ctx.rect(0, panel.y, plotWidth, panel.height);
		ctx.clip();

		for (const bin of visibleBins) {
			const upperY = panel.y + priceScale.priceToY(bin.price + halfBin);
			const lowerY = panel.y + priceScale.priceToY(bin.price - halfBin);
			const top = Math.min(upperY, lowerY);
			const height = Math.max(1, Math.abs(lowerY - upperY) - 1);
			const width = Math.max(1, (bin.quoteVolume / maximumVolume) * profileWidth);
			const isPointOfControl =
				profile.pointOfControl !== null &&
				Math.abs(bin.price - profile.pointOfControl) < profile.binSize / 2;

			ctx.fillStyle = isPointOfControl
				? 'rgba(37, 99, 235, 0.58)'
				: bin.inValueArea
					? 'rgba(59, 130, 246, 0.32)'
					: 'rgba(100, 116, 139, 0.20)';
			ctx.fillRect(right - width, top + 0.5, width, height);
		}

		if (profile.pointOfControl !== null) {
			const pocY = panel.y + priceScale.priceToY(profile.pointOfControl);
			if (pocY >= panel.y && pocY <= panel.y + panel.height) {
				ctx.strokeStyle = 'rgba(96, 165, 250, 0.38)';
				ctx.lineWidth = 1;
				ctx.beginPath();
				ctx.moveTo(Math.max(0, right - profileWidth), pocY + 0.5);
				ctx.lineTo(right, pocY + 0.5);
				ctx.stroke();
			}
		}

		ctx.restore();
	}
}
