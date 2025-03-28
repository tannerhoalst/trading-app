<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartCanvas } from '$lib/trading-charts/ChartCanvas.js';
	import { OverlayCanvas } from '$lib/trading-charts/OverlayCanvas.js';
	import ChartHeader from './ChartHeader.svelte';

	let chartCanvas;
	let overlayCanvas;
	let chartInstance;
	let overlayInstance;

	async function loadCandles() {
		try {
			const response = await fetch('BTCUSDT-candlesticks-2025-03-17-19.json');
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

			const volumeData = data.map((item) => ({
				time: item.time,
				value: item.perp_volume,
				color: '#134965'
			}));
			chartInstance.setVolumeData(volumeData);

			const tapeSpeedData = data.map((item) => ({
				time: item.time,
				value: item.number_of_trades
			}));
			chartInstance.setTapeSpeedData(tapeSpeedData);

			const premiumData = data.map((item) => ({
				time: item.time,
				close: { perp: item.close, spot: item.spot_close }
			}));
			chartInstance.setPremiumData(premiumData);

			let perpCumulative = 0;
			let spotCumulative = 0;
			const perpImbalanceData = data.map((item) => {
				// Record the starting cumulative values as the open.
				const open = { perp: perpCumulative, spot: spotCumulative };

				// Update cumulative values using net volume deltas.
				perpCumulative += item.perp_net_volume_delta;
				spotCumulative += item.spot_net_volume_delta;

				// Record the new cumulative values as the close.
				const close = { perp: perpCumulative, spot: spotCumulative };

				return {
					time: item.time,
					open,
					close
				};
			});
			chartInstance.setPerpImbalanceData(perpImbalanceData);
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
				upColor: '#00C531',
				downColor: '#FF5F5F',
				wickUpColor: '#848484',
				wickDownColor: '#848484'
			},
			rightMargin: 40,
			tapeSpeed: true,
			data: []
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

<!-- Chart container including header and canvases -->
<div class="chart-container">
	<!-- New Chart Header -->
	<ChartHeader pair="BTC/USD" />

	<!-- Container with two layered canvases -->
	<div class="canvas-container">
		<canvas bind:this={chartCanvas} class="chart-canvas"></canvas>
		<canvas bind:this={overlayCanvas} class="overlay-canvas"></canvas>
	</div>
</div>

<style>
	.chart-container {
		display: flex;
		flex-direction: column;
		height: 100%;
	}

	.canvas-container {
		position: relative;
		flex: 1;
		width: 100%;
	}

	.chart-canvas {
		width: 100%;
		height: 100%;
		display: block;
		background-color: #ffffff;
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
