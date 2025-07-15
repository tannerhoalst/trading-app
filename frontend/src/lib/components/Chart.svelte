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
	let connectionStatus = 'disconnected';
	let chartContainer;

	// Remember the last times so we know whether to "new" or "update"
	let lastLoggedTime = null;
	let lastCandleOpenTime = null;
	
	// Track reconnection attempts
	let reconnectAttempts = 0;
	const maxReconnectAttempts = 5;
	const reconnectDelay = 2000; // 2 seconds
	
	// Debug flag
	let debug = false;

	function initializeWebSocket() {
		// Close any existing connection
		if (socket) {
			socket.close();
		}
		
		connectionStatus = 'connecting';
		socket = new WebSocket('ws://127.0.0.1:3001/ws');
		
		socket.onopen = () => {
			console.log('WebSocket connected');
			connectionStatus = 'connected';
			reconnectAttempts = 0;
		};
		
		socket.onmessage = (event) => {
			try {
				const payload = JSON.parse(event.data);
				const t = payload.total_data;

				if (debug) {
					console.log('Received data:', payload);
				}

				// only process each update once
				if (t.current_time !== lastLoggedTime) {
					lastLoggedTime = t.current_time;

					// convert candle_open_time (seconds) → ms
					const openMs = t.candle_open_time * 1000;

					// Process data points
					processNewData(t, openMs);
					
					// Re-render the chart
					chartInstance.render();
					overlayInstance.renderCrosshair();
				}
			} catch (error) {
				console.error('Error processing WebSocket data:', error);
			}
		};

		socket.onerror = (e) => {
			console.error('WebSocket error:', e);
			connectionStatus = 'error';
		};
		
		socket.onclose = (e) => {
			console.log(`WebSocket closed: ${e.code} ${e.reason}`);
			connectionStatus = 'disconnected';
			
			// Try to reconnect if not a clean close
			if (reconnectAttempts < maxReconnectAttempts) {
				reconnectAttempts++;
				console.log(`Attempting to reconnect (${reconnectAttempts}/${maxReconnectAttempts})...`);
				setTimeout(initializeWebSocket, reconnectDelay);
			}
		};
	}
	
	function processNewData(t, openMs) {
		try {
			// 1. Extract data points
			
			// 1a) candle series
			const candlePoint = {
				time: openMs,
				open: t.candle.open,
				high: t.candle.high,
				low: t.candle.low,
				close: t.candle.close,
				volume: t.candle.volume
			};

			// 1b) tape‐speed panel
			const tapePoint = {
				time: openMs,
				raw: t.tape.number_of_trades
			};

			// 1c) perp imbalance panel
			const perpPoint = {
				time: openMs,
				imb: t.imbalance.relative_perp_imbalance,
				oi: t.imbalance.relative_open_interest
			};

			// 1d) premium panel
			const premPoint = {
				time: openMs,
				raw: t.premium.relative_premium
			};

			// 1e) deviation bands
			const deviationPoint = {
				time: openMs,
				vwap: t.bands.vwap,
				outer_upper: t.bands.outer_upper,
				outer_lower: t.bands.outer_lower,
				inner_upper: t.bands.inner_upper,
				inner_lower: t.bands.inner_lower
			};

			// 2. Apply data to chart
			if (lastCandleOpenTime === null || t.candle_open_time !== lastCandleOpenTime) {
				// New candle
				lastCandleOpenTime = t.candle_open_time;
				chartInstance.newCandle(candlePoint);
				chartInstance.newTapeSpeed(tapePoint);
				chartInstance.newPerpImbalance(perpPoint);
				chartInstance.newPremium(premPoint);
				chartInstance.newBands(deviationPoint);
			} else {
				// Update existing candle
				chartInstance.updateCandle(candlePoint);
				chartInstance.updateTapeSpeed(tapePoint);
				chartInstance.updatePerpImbalance(perpPoint);
				chartInstance.updatePremium(premPoint);
			}
		} catch (error) {
			console.error('Error processing data:', error);
		}
	}
	
	function handleResize() {
		if (!chartCanvas || !overlayCanvas || !chartContainer) return;

		const dpr = window.devicePixelRatio || 1;
		const rect = chartContainer.getBoundingClientRect();
		const width = Math.floor(rect.width);
		const height = Math.floor(rect.height);

		chartCanvas.width = width * dpr;
		chartCanvas.height = height * dpr;
		overlayCanvas.width = width * dpr;
		overlayCanvas.height = height * dpr;

		chartCanvas.style.width = `${width}px`;
		chartCanvas.style.height = `${height}px`;
		overlayCanvas.style.width = `${width}px`;
		overlayCanvas.style.height = `${height}px`;

		if (chartInstance) {
			chartInstance.handleResize(width, height);
		}
		if (overlayInstance) {
			overlayInstance.handleResize(width, height);
		}
	}

	onMount(() => {
		// only in the browser:
		console.log('Viewport CSS Width:', window.innerWidth);
		console.log('Viewport CSS Height:', window.innerHeight);
		console.log('Device Pixel Ratio:', window.devicePixelRatio);

		// Force immediate resize to set initial size
		handleResize();
		
		// Add a small delay to ensure DOM is fully rendered
		setTimeout(() => {
			handleResize();
			
			try {
				// Create chart & overlay
				chartInstance = new ChartCanvas(chartCanvas, {
					candleOptions: {
						width: 1 / (window.devicePixelRatio || 1),
						gap: 0,
						upColor: '#4bffb5', // Green
						downColor: '#ff4976', // Red
						wickUpColor: '#4bffb5',
						wickDownColor: '#ff4976',
						borderUpColor: '#4bffb5',
						borderDownColor: '#ff4976'
					},
					rightMargin: 40,
					tapeSpeedColor: '#FFFFFF',
					tapeSpeedWidth: 1,
					imbalanceLineColor: '#FFFFFF',
					imbalanceLineWidth: 1,
					premiumUpColor: '#651319',
					premiumDownColor: '#196513',
					data: []
				});
				
				overlayInstance = new OverlayCanvas(overlayCanvas, chartInstance);
				
				// Force an initial render to make sure everything is initialized
				chartInstance.render();
				overlayInstance.renderCrosshair();
				
				// Debug output
				console.log("Canvas initialized:", 
					chartCanvas.width, "x", chartCanvas.height, 
					"style:", chartCanvas.style.width, "x", chartCanvas.style.height);
	
				// 2) open websocket
				initializeWebSocket();
			} catch (error) {
				console.error('Error initializing chart:', error);
			}
		}, 100); // Short delay to ensure container is fully rendered

		// Event listeners for mouse interactions
		const onMouseMove = (e) => {
			try {
				overlayInstance?.onMouseMove(e);
				overlayInstance?.renderCrosshair();
			} catch (error) {
				console.error('Error handling mouse move:', error);
			}
		};
		
		// Add window resize listener
		window.addEventListener('resize', () => {
			console.log("Window resized");
			document.documentElement.style.setProperty('--app-height', `${window.innerHeight}px`);
			handleResize();
		});
		
		// Mouse move listener for crosshair
		chartContainer?.addEventListener('mousemove', onMouseMove);

		// Add keyboard listener for debug mode toggle
		const onKeyPress = (e) => {
			if (e.key === 'd' && e.ctrlKey) {
				debug = !debug;
				console.log(`Debug mode: ${debug ? 'enabled' : 'disabled'}`);
			}
		};
		window.addEventListener('keydown', onKeyPress);

		return () => {
			// Cleanup WebSocket
			if (socket) {
				socket.close();
			}
			
			// Cleanup overlay instance
			if (overlayInstance) {
				overlayInstance.cleanup();
			}
			
			// Remove event listeners
			window.removeEventListener('resize', handleResize);
			chartContainer?.removeEventListener('mousemove', onMouseMove);
			window.removeEventListener('keydown', onKeyPress);
			
			console.log('Chart component destroyed and cleaned up');
		};
	});
</script>

<div class="chart-container">
	<ChartHeader pair="BTC/USD" connectionStatus={connectionStatus} />
	<div class="chart-area" bind:this={chartContainer}>
		<canvas bind:this={chartCanvas} class="chart-canvas"></canvas>
		<canvas bind:this={overlayCanvas} class="overlay-canvas"></canvas>
	</div>
</div>

<style>
	:global(html),
	:global(body) {
		margin: 0;
		padding: 0;
		width: 100vw;
		height: 100vh;
		background: black;
		overflow: hidden;
	}

	.chart-container {
		position: relative;
		width: 100%;
		height: 100%;
		background-color: black;
	}

	.chart-area {
		position: absolute;
		top: 0;
		left: 0;
		width: 100%;
		height: 100%;
	}

	.chart-canvas,
	.overlay-canvas {
		position: absolute;
		top: 0;
		left: 0;
		width: 100%;
		height: 100%;
	}
</style>
