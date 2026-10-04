// Bloomberg-inspired terminal colors shared by the three indicator panes.
export const INDICATOR_PALETTE = {
	orange: '#ff9900',
	green: '#00cc00',
	red: '#ff3333',
	blue: '#0066ff'
};

export function indicatorColorWithOpacity(color, opacity) {
	const rgb = [1, 3, 5].map((offset) => Number.parseInt(color.slice(offset, offset + 2), 16));
	return `rgba(${rgb.join(', ')}, ${opacity})`;
}
