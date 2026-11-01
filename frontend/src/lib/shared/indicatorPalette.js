// Bloomberg-inspired terminal colors shared by the three indicator panes.
export const INDICATOR_PALETTE = {
	orange: '#ff9900',
	green: '#00cc00',
	red: '#ff3333',
	blue: '#0066ff'
};

// A shared blood red / cool cyan pair, subdued against the pure-black chart.
export const SIGNAL_PALETTE = {
	red: '#d02030',
	cyan: '#2596be',
	opacity: 0.5
};

export const CVD_BACKGROUND_STYLE = {
	positiveColor: SIGNAL_PALETTE.red,
	negativeColor: SIGNAL_PALETTE.cyan,
	maxOpacity: SIGNAL_PALETTE.opacity,
	intensityPower: 1.5
};

export const FUNDING_FILL_STYLE = {
	positiveColor: SIGNAL_PALETTE.cyan,
	negativeColor: SIGNAL_PALETTE.red,
	maxOpacity: SIGNAL_PALETTE.opacity,
	fadePower: 2
};

export const PREMIUM_FILL_STYLE = {
	positiveColor: SIGNAL_PALETTE.red,
	negativeColor: SIGNAL_PALETTE.cyan,
	maxOpacity: SIGNAL_PALETTE.opacity,
	fadePower: 2
};

export function indicatorColorWithOpacity(color, opacity) {
	const rgb = [1, 3, 5].map((offset) => Number.parseInt(color.slice(offset, offset + 2), 16));
	return `rgba(${rgb.join(', ')}, ${opacity})`;
}
