<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartCanvas } from '$lib/trading-charts/ChartCanvas.js';
	import { OverlayCanvas } from '$lib/trading-charts/OverlayCanvas.js';
	import ChartHeader from './ChartHeader.svelte';

	let chartCanvas;
	let overlayCanvas;
	let chartInstance;
	let overlayInstance;
	let socket;

	// Remember the last times so we know whether to "new" or "update"
	let lastLoggedTime = null;
	let lastCandleOpenTime = null;

	onMount(() => {
		// only in the browser:
		console.log('Viewport CSS Width:', window.innerWidth);
		console.log('Viewport CSS Height:', window.innerHeight);
		console.log('Device Pixel Ratio:', window.devicePixelRatio);

		// 1) create your chart & overlay
		chartInstance = new ChartCanvas(chartCanvas, {
			candleOptions: {
				width: 1 / (window.devicePixelRatio || 1),
				gap: 0,
				upColor: '#FFFFFF',
				downColor: '#FFFFFF',
				wickUpColor: '#FFFFFF',
				wickDownColor: '#FFFFFF'
			},
			rightMargin: 40,
			tapeSpeed: true,
			data: []
		});
		overlayInstance = new OverlayCanvas(overlayCanvas, chartInstance);

		// 2) open websocket
		socket = new WebSocket('ws://127.0.0.1:3001/ws');
		socket.onmessage = (event) => {
			try {
				const payload = JSON.parse(event.data);
				const t = payload.total_data;

				// only process each update once
				if (t.current_time !== lastLoggedTime) {
					lastLoggedTime = t.current_time;
					console.log(JSON.stringify(payload, null, 2));

					// convert candle_open_time (seconds) → ms
					const openMs = t.candle_open_time * 1000;

					// 2a) candle series
					const candlePoint = {
						time: openMs,
						open: t.candle.open,
						high: t.candle.high,
						low: t.candle.low,
						close: t.candle.close,
						volume: t.candle.volume
					};

					// 2b) tape‐speed panel
					const tapePoint = {
						time: openMs,
						raw: t.tape.number_of_trades
					};

					// 2c) perp imbalance panel
					const perpPoint = {
						time: openMs,
						imb: t.imbalance.relative_perp_imbalance,
						oi: t.imbalance.relative_open_interest
					};

					// 2d) premium panel
					const premPoint = {
						time: openMs,
						raw: t.premium.relative_premium
					};

					// 2e) deviation bands
					const deviationPoint = {
						time: openMs,
						vwap: t.bands.vwap,
						outer_upper: t.bands.outer_upper,
						outer_lower: t.bands.outer_lower,
						inner_upper: t.bands.inner_upper,
						inner_lower: t.bands.inner_lower
					};

					if (lastCandleOpenTime === null || t.candle_open_time !== lastCandleOpenTime) {
						lastCandleOpenTime = t.candle_open_time;
						chartInstance.newCandle(candlePoint);
						chartInstance.newTapeSpeed(tapePoint);
						chartInstance.newPerpImbalance(perpPoint);
						chartInstance.newPremium(premPoint);
						chartInstance.newBands(deviationPoint);
					} else {
						chartInstance.updateCandle(candlePoint);
						chartInstance.updateTapeSpeed(tapePoint);
						chartInstance.updatePerpImbalance(perpPoint);
						chartInstance.updatePremium(premPoint);
					}

					// 3) finally re‐draw all panels
					chartInstance.render();
					overlayInstance.renderCrosshair();
				}
			} catch (error) {
				console.error('Error parsing WebSocket data:', error);
			}
		};

		socket.onerror = (e) => console.error('WebSocket error:', e);
		socket.onclose = () => console.log('WebSocket closed');

		const onMouseMove = (e) => {
			overlayInstance?.onMouseMove(e);
			overlayInstance?.renderCrosshair();
		};
		window.addEventListener('mousemove', onMouseMove);

		onDestroy(() => {
			socket?.close();
			window.removeEventListener('mousemove', onMouseMove);
		});
	});
</script>

<main class="w-screen h-screen flex flex-col">
	<ChartHeader pair="BTC/USD" />
	<div class="flex-1 relative">
		<canvas bind:this={chartCanvas} class="absolute inset-0"></canvas>
		<canvas bind:this={overlayCanvas} class="absolute inset-0"></canvas>
	</div>
</main>

<style>
	:global(html),
	:global(body),
	:global(main) {
		margin: 0;
		padding: 0;
		width: 100%;
		height: 100%;
		background: #f4f4f4;
	}
</style>
