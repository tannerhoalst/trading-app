<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartCanvas } from '$lib/trading-charts/ChartCanvas.js';
	import { OverlayCanvas } from '$lib/trading-charts/OverlayCanvas.js';

	let chartCanvas;
	let overlayCanvas;
	let chartInstance;
	let overlayInstance;

	async function loadCandles() {
		try {
			const response = await fetch('BTCUSDT-candlesticks-2025-03-17.json');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data = await response.json();

			// Set candlestick data.
			const candleData = data.map((item) => ({
				time: item.time,
				open: item.open,
				high: item.high,
				low: item.low,
				close: item.close,
				volume: item.perp_volume
			}));
			chartInstance.setData(candleData);

			// Map volume data (using perp_volume; adjust if needed).
			const volumeData = data.map((item) => ({
				time: item.time,
				value: item.perp_volume, // Use item.spot_volume or a combination if needed.
				color: '#134965'
			}));
			chartInstance.setVolumeData(volumeData);

			// Set CVD data using perp_net_volume_delta.
			let cumulative = 0;
			const cvdData = data.map((item) => {
				const open = cumulative;
				cumulative += item.perp_net_volume_delta;
				const close = cumulative;
				return {
					time: item.time,
					open,
					high: Math.max(open, close),
					low: Math.min(open, close),
					close,
					value: close,
					color: '#134965'
				};
			});
			chartInstance.setCvdData(cvdData);

			// Set indicator window sizes on the CVD renderer.
			chartInstance.cvdRenderer.setIndicatorOptions({
				maWindowSize: 200,
				stdWindowSize: 200
			});

			// (Optional) Tape speed data can be added here.

			// Render the static chart.
			chartInstance.render();
		} catch (error) {
			console.error('Error loading candle data:', error);
		}
	}

	onMount(() => {
		// Create the static chart instance.
		chartInstance = new ChartCanvas(chartCanvas, {
			candleOptions: {
				width: 1 / (window.devicePixelRatio || 1),
				gap: 0,
				upColor: '#4AFEB4',
				downColor: '#FE4976',
				wickUpColor: '#828DA1',
				wickDownColor: '#828DA1'
			},
			rightMargin: 40,
			data: [] // Optionally pass initial data.
		});

		// Create the overlay instance and pass the static chart instance.
		overlayInstance = new OverlayCanvas(overlayCanvas, chartInstance);

		loadCandles();
	});

	onDestroy(() => {
		chartInstance = null;
		overlayInstance = null;
	});
</script>

<!-- Container with two layered canvases -->
<div class="canvas-container">
	<canvas bind:this={chartCanvas} class="chart-canvas"></canvas>
	<canvas bind:this={overlayCanvas} class="overlay-canvas"></canvas>
</div>

<style>
	.canvas-container {
		position: relative;
		width: 100%;
		height: 100%;
	}
	.chart-canvas {
		width: 100%;
		height: 100%;
		display: block;
		background-color: #000101;
	}
	.overlay-canvas {
		position: absolute;
		top: 0;
		left: 0;
		width: 100%;
		height: 100%;
		pointer-events: auto;
		background-color: transparent;
	}
</style>
