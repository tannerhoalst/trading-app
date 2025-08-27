<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartCanvas } from '$lib/trading-charts/ChartCanvas.js';
	import { OverlayCanvas } from '$lib/trading-charts/OverlayCanvas.js';
	import ChartHeader from './ChartHeader.svelte';
	import { getWebSocketUrl } from '$lib/config.js';

	let chartCanvas;
	let overlayCanvas;
	let chartInstance;
	let overlayInstance;
	let socket;
	let connectionStatus = 'disconnected';
	let chartContainer;
	let isInitialized = false;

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
			socket = null;
		}
		
		connectionStatus = 'connecting';
		const wsUrl = getWebSocketUrl();
		console.log('Connecting to:', wsUrl);
		socket = new WebSocket(wsUrl);
		
		socket.onopen = () => {
			connectionStatus = 'connected';
			reconnectAttempts = 0;
		};
		
		socket.onmessage = (event) => {
			try {
				const payload = JSON.parse(event.data);
				console.log(JSON.stringify(payload, null, 2));
				
				// Check message type
				if (payload.type === 'historical') {
					console.log(`📊 Received ${payload.count} unique historical candles`);
					
					// Reset tracking variables for historical load
					lastLoggedTime = null;
					lastCandleOpenTime = null;
					
					// Process all historical candles (each is guaranteed to be unique now)
					for (const historicalData of payload.data) {
						const openMs = historicalData.candle_open_time * 1000;
						lastCandleOpenTime = historicalData.candle_open_time;
						lastLoggedTime = historicalData.current_time;
						
						// Each historical entry is a unique candle
						processHistoricalCandle(historicalData, openMs);
					}
					
					// Render once after all historical data is loaded
					if (chartInstance) {
						chartInstance.render();
						console.log(`✅ Historical data loaded and rendered - ${payload.count} candles`);
					}
				} else if (payload.type === 'relative_update') {
					// Handle relative value updates
					console.log(`📈 Received ${payload.updates.length} relative value updates`);
					processRelativeUpdates(payload.updates);
					if (chartInstance) {
						chartInstance.render();
					}
				} else {
					// Live data update (existing logic)
					const t = payload.total_data;

					// only process each update once
					if (t.current_time !== lastLoggedTime) {
						lastLoggedTime = t.current_time;

						// convert candle_open_time (seconds) → ms
						const openMs = t.candle_open_time * 1000;

						// Process data points
						processNewData(t, openMs);
						
						// Re-render the chart
						if (chartInstance) {
							chartInstance.render();
						}
					}
				}
			} catch (error) {
				console.error('Error processing WebSocket data:', error);
			}
		};
		
		socket.onerror = (error) => {
			console.error('WebSocket error:', error);
			connectionStatus = 'error';
		};
		
		socket.onclose = () => {
			connectionStatus = 'disconnected';
			
			// Attempt to reconnect if we haven't exceeded max attempts
			if (reconnectAttempts < maxReconnectAttempts && isInitialized) {
				reconnectAttempts++;
				setTimeout(() => {
					console.log(`Reconnecting... (attempt ${reconnectAttempts}/${maxReconnectAttempts})`);
					initializeWebSocket();
				}, reconnectDelay);
			}
		};
	}

	function processHistoricalCandle(t, openMs) {
		if (!chartInstance) return;
		
		try {
			// Prepare data points same as processNewData
			const candlePoint = {
				time: openMs,
				open: t.candle.open,
				high: t.candle.high,
				low: t.candle.low,
				close: t.candle.close,
				volume: t.candle.volume
			};

			const tapePoint = {
				time: openMs,
				raw: t.tape.relative_tape_speed || t.tape.number_of_trades || 0
			};

			const perpPoint = {
				time: openMs,
				imb: t.imbalance.relative_perp_imbalance,
				oi: t.imbalance.relative_open_interest
			};

			const premPoint = {
				time: openMs,
				raw: t.premium.relative_premium
			};

			const deviationPoint = {
				time: openMs,
				vwap: t.bands.vwap,
				outer_upper: t.bands.outer_upper,
				outer_lower: t.bands.outer_lower,
				inner_upper: t.bands.inner_upper,
				inner_lower: t.bands.inner_lower
			};

			// Always treat as new candle for historical data
			chartInstance.newCandle(candlePoint);
			chartInstance.newTapeSpeed(tapePoint);
			chartInstance.newPerpImbalance(perpPoint);
			chartInstance.newPremium(premPoint);
			chartInstance.newBands(deviationPoint);
		} catch (error) {
			console.error('Error processing historical candle:', error);
		}
	}
	
	function processRelativeUpdates(updates) {
		if (!chartInstance) return;
		
		try {
			// Update existing data points with new relative values
			for (const update of updates) {
				const openMs = update.candle_open_time * 1000;
				
				// Update tape speed relative value
				chartInstance.updateTapeSpeed({
					time: openMs,
					raw: update.relative_tape_speed
				});
				
				// Update perp imbalance relative values
				chartInstance.updatePerpImbalance({
					time: openMs,
					imb: update.relative_perp_imbalance,
					oi: update.relative_open_interest
				});
				
				// Update premium relative value
				chartInstance.updatePremium({
					time: openMs,
					raw: update.relative_premium
				});
			}
			console.log(`✅ Updated ${updates.length} data points with new relative values`);
		} catch (error) {
			console.error('Error processing relative updates:', error);
		}
	}
	
	function processNewData(t, openMs) {
		if (!chartInstance) return;
		
		try {
			// 1) prepare data points from real-time feed
			// 1a) candle panel
			const candlePoint = {
				time: openMs,
				open: t.candle.open,
				high: t.candle.high,
				low: t.candle.low,
				close: t.candle.close,
				volume: t.candle.volume
			};

			// 1b) tape‐speed panel
			// Try relative_tape_speed since number_of_trades is always 0
			const tapePoint = {
				time: openMs,
				raw: t.tape.relative_tape_speed || t.tape.number_of_trades || 0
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
				console.log(`New candle at ${new Date(openMs).toISOString()}`);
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
	
	// Store event handlers for cleanup
	let onResize, onMouseMove, onKeyPress;

	onMount(() => {
		// Prevent multiple initializations
		if (isInitialized) {
			console.warn('Chart already initialized, skipping...');
			return;
		}
		isInitialized = true;

		// Force immediate resize to set initial size
		handleResize();
		
		// Event handlers
		onResize = () => {
			document.documentElement.style.setProperty('--app-height', `${window.innerHeight}px`);
			handleResize();
		};
		
		onMouseMove = (e) => {
			try {
				overlayInstance?.onMouseMove(e);
				overlayInstance?.renderCrosshair();
			} catch (error) {
				console.error('Error handling mouse move:', error);
			}
		};
		
		onKeyPress = (e) => {
			if (e.key === 'd' && e.ctrlKey) {
				debug = !debug;
			}
		};
		
		// Add a small delay to ensure DOM is fully rendered
		const initTimer = setTimeout(() => {
			handleResize();
			
			try {
				// Create chart & overlay
				chartInstance = new ChartCanvas(chartCanvas, {
					candleOptions: {
						width: 1 / (window.devicePixelRatio || 1),
						gap: 0,
						upColor: '#4bffb5', // Green
						downColor: '#ff4976', // Red
						wickUpColor: '#808080',
						wickDownColor: '#808080',
						borderUpColor: '#4bffb5',
						borderDownColor: '#ff4976'
					},
					rightMargin: 80, // Increased for better label visibility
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
				
				// 2) open websocket
				initializeWebSocket();
			} catch (error) {
				console.error('Error initializing chart:', error);
			}
		}, 100); // Short delay to ensure container is fully rendered

		// Add event listeners
		window.addEventListener('resize', onResize);
		chartContainer?.addEventListener('mousemove', onMouseMove);
		window.addEventListener('keydown', onKeyPress);
		
		// Cleanup function
		return () => {
			clearTimeout(initTimer);
		};
	});
	
	onDestroy(() => {
		isInitialized = false;
		
		// Cleanup WebSocket
		if (socket) {
			socket.close();
			socket = null;
		}
		
		// Cleanup chart instance
		if (chartInstance && chartInstance.dispose) {
			chartInstance.dispose();
			chartInstance = null;
		}
		
		// Cleanup overlay instance
		if (overlayInstance && overlayInstance.cleanup) {
			overlayInstance.cleanup();
			overlayInstance = null;
		}
		
		// Remove event listeners
		if (onResize) window.removeEventListener('resize', onResize);
		if (onMouseMove) chartContainer?.removeEventListener('mousemove', onMouseMove);
		if (onKeyPress) window.removeEventListener('keydown', onKeyPress);
	});
</script>

<div class="chart-container">
	<div class="chart-header">
		<ChartHeader 
			connectionStatus={connectionStatus} 
			{reconnectAttempts}
			{maxReconnectAttempts}
		/>
	</div>
	<div class="chart-area" bind:this={chartContainer}>
		<canvas bind:this={chartCanvas} class="chart-canvas"></canvas>
		<canvas bind:this={overlayCanvas} class="overlay-canvas"></canvas>
	</div>
</div>

<style>
	.chart-container {
		position: relative;
		width: 100%;
		height: 100%;
		display: flex;
		flex-direction: column;
		background: #000;
		overflow: hidden;
	}

	.chart-header {
		position: relative;
		z-index: 10;
		background: #0a0a0a;
		border-bottom: 1px solid #1a1a1a;
	}

	.chart-area {
		position: relative;
		flex: 1;
		width: 100%;
		overflow: hidden;
		background: #000;
	}

	.chart-canvas, .overlay-canvas {
		position: absolute;
		top: 0;
		left: 0;
		width: 100%;
		height: 100%;
		image-rendering: -moz-crisp-edges;
		image-rendering: -webkit-crisp-edges;
		image-rendering: pixelated;
		image-rendering: crisp-edges;
	}

	.overlay-canvas {
		pointer-events: auto;
		z-index: 1;
	}
</style>