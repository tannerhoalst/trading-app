<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartCanvas } from '$lib/trading-charts/ChartCanvas.js';
	import { OverlayCanvas } from '$lib/trading-charts/OverlayCanvas.js';
	import ChartHeader from './ChartHeader.svelte';

	let chartCanvas;
	let overlayCanvas;
	let chartInstance;
	let overlayInstance;

	async function connectToWebSocket() {
		const socket = new WebSocket('ws://127.0.0.1:3001/ws');

		socket.onmessage = (event) => {
			try {
				const data = JSON.parse(event.data);

				const candleData = data.map((item) => ({
					time: item.candle.time,
					open: item.candle.open,
					high: item.candle.high,
					low: item.candle.low,
					close: item.candle.close,
					volume: item.candle.volume
				}));
				chartInstance.setData(candleData);

				const volumeData = data.map((item) => ({
					time: item.candle.time,
					value: item.candle.volume,
					color: '#134965'
				}));
				chartInstance.setVolumeData(volumeData);

				const tapeSpeedData = data.map((item) => ({
					time: item.tape.time,
					value: item.tape.relative_tape_speed
				}));
				chartInstance.setTapeSpeedData(tapeSpeedData);

				const premiumData = data.map((item) => ({
					time: item.premium.time,
					value: item.premium.relative_premium
				}));
				chartInstance.setPremiumData(premiumData);

				const perpImbalanceData = data.map((item) => ({
					time: item.imbalance.time,
					value: item.imbalance.relative_perp_imbalance
				}));
				chartInstance.setPerpImbalanceData(perpImbalanceData);

				chartInstance.render();
			} catch (error) {
				console.error('Error parsing WebSocket data:', error);
			}
		};

		socket.onerror = (e) => console.error('WebSocket error:', e);
		socket.onclose = () => console.log('WebSocket connection closed');
	}

	// Helper: Check if the event occurred inside the overlay canvas.
	function isInsideOverlay(e) {
		if (!overlayCanvas) return false;
		const rect = overlayCanvas.getBoundingClientRect();
		return (
			e.clientX >= rect.left &&
			e.clientX <= rect.right &&
			e.clientY >= rect.top &&
			e.clientY <= rect.bottom
		);
	}

	// Global event handlers attached to the window.
	function handleWindowMouseMove(e) {
		if (!overlayInstance) return;
		if (isInsideOverlay(e)) {
			overlayInstance.onMouseMove(e);
		} else {
			overlayInstance.onMouseLeave(e);
		}
	}

	function handleWindowMouseDown(e) {
		if (overlayInstance && isInsideOverlay(e)) {
			overlayInstance.onMouseDown(e);
		}
	}

	function handleWindowMouseUp(e) {
		if (overlayInstance && isInsideOverlay(e)) {
			overlayInstance.onMouseUp(e);
		}
	}

	onMount(() => {
		// Only run this code on the client.
		if (typeof window !== 'undefined') {
			// Create the chart instance.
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

			// Create the overlay instance, which uses window.devicePixelRatio internally.
			overlayInstance = new OverlayCanvas(overlayCanvas, chartInstance);

			connectToWebSocket();

			// Attach global event listeners.
			window.addEventListener('mousemove', handleWindowMouseMove);
			window.addEventListener('mousedown', handleWindowMouseDown);
			window.addEventListener('mouseup', handleWindowMouseUp);
		}
	});

	onDestroy(() => {
		if (typeof window !== 'undefined') {
			window.removeEventListener('mousemove', handleWindowMouseMove);
			window.removeEventListener('mousedown', handleWindowMouseDown);
			window.removeEventListener('mouseup', handleWindowMouseUp);
		}
		chartInstance = null;
		overlayInstance = null;
	});
</script>

<!--
  Since we’re not attaching event listeners to the container element,
  we can use plain markup here without tabindex or ARIA role adjustments.
-->
<div class="chart-container">
	<ChartHeader pair="BTC/USD" />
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
		position: relative;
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
