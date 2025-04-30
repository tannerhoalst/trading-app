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
	let lastCandleTime = null;
	let lastTapeTime = null;
	let lastPerpTime = null;
	let lastPremiumTime = null;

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
				upColor: '#00C531',
				downColor: '#FF5F5F',
				wickUpColor: '#848484',
				wickDownColor: '#848484'
			},
			rightMargin: 40,
			tapeSpeed: true,
			data: []
		});
		overlayInstance = new OverlayCanvas(overlayCanvas, chartInstance);

		// 2) open websocket
		socket = new WebSocket('ws://127.0.0.1:3001/ws');
		socket.onmessage = (evt) => {
			try {
				const payload = JSON.parse(evt.data);
				const t = payload.total_data;

				// 2a) candle series
				const candlePoint = {
					time: t.candle_open_time,
					open: t.candle.open,
					high: t.candle.high,
					low: t.candle.low,
					close: t.candle.close,
					volume: t.candle.volume
				};
				if (t.candle_open_time !== lastCandleTime) {
					lastCandleTime = t.candle_open_time;
					chartInstance.newCandle(candlePoint);
				} else {
					chartInstance.updateCandle(candlePoint);
				}

				// 2b) volume vs tape‐speed panel
				//  if you’re in tapeSpeed mode, use these next two;
				//  if you’re in volume mode you can do similar for volume
				const tapePoint = {
					time: t.current_time,
					tape: {
						raw: t.tape.relative_tape_speed,
						y: payload.tape_speed_y
					}
				};
				if (t.current_time !== lastTapeTime) {
					lastTapeTime = t.current_time;
					chartInstance.newTapeSpeed(tapePoint);
				} else {
					chartInstance.updateTapeSpeed(tapePoint);
				}

				// 2c) perp imbalance panel
				const perpPoint = {
					time: t.current_time,
					imbalance: {
						raw: t.imbalance.relative_perp_imbalance,
						y: payload.perp_imbalance_y
					}
				};
				if (t.current_time !== lastPerpTime) {
					lastPerpTime = t.current_time;
					chartInstance.newPerpImbalance(perpPoint);
				} else {
					chartInstance.updatePerpImbalance(perpPoint);
				}

				// 2d) premium panel
				const premPoint = {
					time: t.current_time,
					premium: {
						raw: t.premium.relative_premium,
						y: payload.premium_y
					}
				};
				if (t.current_time !== lastPremiumTime) {
					lastPremiumTime = t.current_time;
					chartInstance.newPremium(premPoint);
				} else {
					chartInstance.updatePremium(premPoint);
				}

				// 3) finally re‐draw all panels
				chartInstance.render();
			} catch (err) {
				console.error('Error parsing WS payload', err);
			}
		};
		socket.onerror = (e) => console.error('WebSocket error:', e);
		socket.onclose = () => console.log('WebSocket closed');

		// optional overlay mouse handling
		const onMouseMove = (e) => overlayInstance?.onMouseMove(e);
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
