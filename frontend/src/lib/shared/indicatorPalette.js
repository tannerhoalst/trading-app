// Bloomberg-inspired terminal colors shared by the three indicator panes.
export const INDICATOR_PALETTE = {
	orange: '#ff9900',
	green: '#00cc00',
	red: '#ff3333',
	blue: '#0066ff'
};

// Dedicated low-intensity colors for the CVD backdrop; foreground traces keep their palette.
export const CVD_BACKGROUND_STYLE = {
	positiveColor: '#cc5661',
	negativeColor: '#4399a5',
	maxOpacity: 0.45,
	intensityPower: 1.5
};

export const FUNDING_FILL_STYLE = {
	positiveColor: '#43956a',
	negativeColor: '#cc5661',
	maxOpacity: 0.4,
	fadePower: 2
};

export function indicatorColorWithOpacity(color, opacity) {
	const rgb = [1, 3, 5].map((offset) => Number.parseInt(color.slice(offset, offset + 2), 16));
	return `rgba(${rgb.join(', ')}, ${opacity})`;
}
