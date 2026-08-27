/**
 * Right-edge open-interest-change profile for the loaded BTCUSDT perpetual session.
 * Each bin is net: green represents increasing OI and red represents decreasing OI.
 */
export class OpenInterestProfileRenderer {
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

		const maximumActivity = Math.max(...visibleBins.map((bin) => bin.openInterestActivity));
		if (!Number.isFinite(maximumActivity) || maximumActivity <= 0) return;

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
			const width = Math.max(1, (bin.openInterestActivity / maximumActivity) * profileWidth);
			const alpha = 0.36;

			ctx.fillStyle =
				bin.netOpenInterest > 0 ? `rgba(34, 197, 94, ${alpha})` : `rgba(239, 68, 68, ${alpha})`;
			ctx.fillRect(right - width, top + 0.5, width, height);
		}

		if (profile.pointOfControl !== null) {
			const pocY = panel.y + priceScale.priceToY(profile.pointOfControl);
			if (pocY >= panel.y && pocY <= panel.y + panel.height) {
				const pocBin = profile.bins.find(
					(bin) => Math.abs(bin.price - profile.pointOfControl) < halfBin
				);
				ctx.strokeStyle =
					pocBin?.netOpenInterest < 0 ? 'rgba(239, 68, 68, 0.62)' : 'rgba(34, 197, 94, 0.62)';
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
