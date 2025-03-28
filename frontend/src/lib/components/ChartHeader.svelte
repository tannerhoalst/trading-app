<script>
	// Trading pair can be passed as a prop (default "BTC/USD")
	export let pair = 'BTCUSD';

	// Timeframe options and selected state
	let selectedTimeframe = '1m';
	const timeframes = ['15s', '1m', '5m', '15m', '1h'];

	// --- Time Bar Canvas Setup ---
	// The total CSS width is 504px (24 hours × 21px per hour).
	// The total CSS height is 21px.
	const canvasWidth = 504;
	const canvasHeight = 17;

	let timeBarCanvas;
	let dpr = 1; // updated onMount

	/**
	 * Return a color for each hour (0–23). If outside your defined sessions,
	 * return "transparent" so the block remains see-through.
	 */
	function getSessionColor(hour) {
		const inAsia = hour >= 0 && hour < 9;
		const inLondon = hour >= 8 && hour < 17;
		const inNY = hour >= 13 && hour < 22;

		// Overlapping sessions
		if (inAsia && inLondon) return '#FF00FF'; // Magenta (Red + Blue)
		if (inLondon && inNY) return '#00FFFF'; // Cyan (Blue + Green)

		// Individual sessions
		if (inAsia) return '#FF0000'; // Red: Asia
		if (inLondon) return '#0000FF'; // Blue: London
		if (inNY) return '#00FF00'; // Green: New York

		return 'transparent'; // No active session
	}

	/**
	 * Draw the 24-hour day bar. Each hour is 21px wide in CSS.
	 * We use device-pixel coordinates to place 1px lines exactly.
	 */
	function drawTimeBar() {
		if (!timeBarCanvas) return;

		const ctx = timeBarCanvas.getContext('2d');
		// On the client, read the devicePixelRatio
		dpr = (typeof window !== 'undefined' && window.devicePixelRatio) || 1;

		// Set the canvas resolution in device pixels:
		timeBarCanvas.width = canvasWidth * dpr;
		timeBarCanvas.height = canvasHeight * dpr;
		// Match the CSS size (so it displays at 504×21 in layout):
		timeBarCanvas.style.width = canvasWidth + 'px';
		timeBarCanvas.style.height = canvasHeight + 'px';

		// Disable smoothing so edges don’t get antialiased:
		ctx.imageSmoothingEnabled = false;
		ctx.mozImageSmoothingEnabled = false;
		ctx.webkitImageSmoothingEnabled = false;
		ctx.msImageSmoothingEnabled = false;

		// Clear everything
		ctx.clearRect(0, 0, timeBarCanvas.width, timeBarCanvas.height);

		// Each hour block is 21 CSS px, i.e. 21*dpr device px
		const blockWidth = 17 * dpr;
		const totalHeight = canvasHeight * dpr;

		// Draw each hour block
		for (let hr = 0; hr < 24; hr++) {
			const x = hr * blockWidth;
			const color = getSessionColor(hr);
			if (color !== 'transparent') {
				ctx.fillStyle = color;
				ctx.fillRect(x, 0, blockWidth, totalHeight);
			}
		}

		// Draw the white horizontal line (1 device pixel tall) across the center
		ctx.fillStyle = '#FFFFFF';
		// The middle row in device pixels:
		const lineY = Math.floor(totalHeight / 2);
		ctx.fillRect(0, lineY, timeBarCanvas.width, 1);

		// Draw 1 device pixel wide white vertical bars at the left & right edges
		ctx.fillRect(0, 0, 1, totalHeight);
		ctx.fillRect(timeBarCanvas.width - 1, 0, 1, totalHeight);
	}

	/**
	 * Called when a timeframe button is clicked.
	 */
	function selectTimeframe(tf) {
		selectedTimeframe = tf;
		// Dispatch an event if needed.
	}

	import { onMount } from 'svelte';
	onMount(() => {
		drawTimeBar();
	});
</script>

<div class="chart-header">
	<!-- Trading pair display -->
	<div class="trading-pair">{pair}</div>

	<!-- Timeframe options -->
	<div class="timeframes">
		{#each timeframes as tf}
			<button class:selected={tf === selectedTimeframe} on:click={() => selectTimeframe(tf)}>
				{tf}
			</button>
		{/each}
	</div>

	<!-- Time-of-day bar drawn on canvas -->
	<canvas bind:this={timeBarCanvas} class="time-bar-canvas"></canvas>

	<!-- Live indicator (green circle) -->
	<div class="live-indicator"></div>
</div>

<style>
	.chart-header {
		cursor: crosshair !important;
		position: absolute;
		top: 0;
		left: 0;
		right: 0;
		z-index: 10;
		padding: 10px;
		gap: 15px;
		display: flex;
		align-items: center;

		/* Force transparent background. */
		background-color: transparent !important;

		font-family: Calibri, sans-serif;
	}

	.trading-pair {
		font-size: 1em;
	}

	.timeframes button {
		margin: 0 5px;
		padding: 5px 10px;
		border: none;
		background: none;
		cursor: pointer;
		font-size: 1em;
		color: inherit;
	}
	.timeframes button.selected {
		text-decoration: underline;
	}

	.live-indicator {
		width: 12px;
		height: 12px;
		border-radius: 50%;
		background-color: green;
	}
</style>
