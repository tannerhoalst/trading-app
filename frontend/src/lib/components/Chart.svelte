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
	let dataLoadingProgress = { loaded: 0, total: 0, isLoading: false };
	let chartContainer;
	let isInitialized = false;
	let crosshairEnabled = false;  // Start disabled for better performance
	let deviationBandsEnabled = false;  // Start disabled for better performance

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
		socket = new WebSocket(wsUrl);
		
		socket.onopen = () => {
			connectionStatus = 'connected';
			reconnectAttempts = 0;
		};
		
		socket.onmessage = (event) => {
			try {
				const payload = JSON.parse(event.data);
				//here is our live data payload
				console.log(JSON.stringify(payload, null, 2));
				
				// Check message type
				if (payload.type === 'historical') {
					// Log open interest data from historical candles
					const oiData = payload.data.map((t, idx) => ({
						index: idx,
						time: new Date(t.candle_open_time).toISOString(),
						open_interest: t.imbalance.open_interest,
						relative_open_interest: t.imbalance.relative_open_interest
					}));
					
					// Reset tracking variables for historical load
					lastLoggedTime = null;
					lastCandleOpenTime = null;
					
					// Progressive loading strategy
					const allData = payload.data;
					const totalPoints = allData.length;
					
					// Load last 2 days first (2880 points) for fast initial render
					const initialBatch = Math.min(2880, totalPoints);
					const initialData = allData.slice(-initialBatch);
					
					// Update loading progress
					dataLoadingProgress = {
						loaded: initialBatch,
						total: totalPoints,
						isLoading: totalPoints > initialBatch
					};
					
					// Process initial batch immediately
					for (const historicalData of initialData) {
						const openMs = historicalData.candle_open_time * 1000;
						lastCandleOpenTime = historicalData.candle_open_time;
						lastLoggedTime = historicalData.current_time;
						processHistoricalCandle(historicalData, openMs);
					}
					
					// Render immediately after initial batch
					if (chartInstance) {
						chartInstance.render();
					}
					
					// Load remaining data in background if there's more
					if (totalPoints > initialBatch) {
						const remainingData = allData.slice(0, -initialBatch);
						const chunkSize = 500; // Process 500 points at a time
						let currentIndex = 0;
						let totalLoaded = initialBatch;
						
						const processNextChunk = () => {
							const chunk = remainingData.slice(currentIndex, currentIndex + chunkSize);
							
							for (const historicalData of chunk) {
								const openMs = historicalData.candle_open_time * 1000;
								processHistoricalCandle(historicalData, openMs);
							}
							
							currentIndex += chunkSize;
							totalLoaded += chunk.length;
							
							// Update loading progress
							dataLoadingProgress = {
								loaded: totalLoaded,
								total: totalPoints,
								isLoading: currentIndex < remainingData.length
							};
							
							// Schedule next chunk or final render
							if (currentIndex < remainingData.length) {
								// Use requestIdleCallback if available, otherwise setTimeout
								if ('requestIdleCallback' in window) {
									requestIdleCallback(processNextChunk, { timeout: 100 });
								} else {
									setTimeout(processNextChunk, 10);
								}
							} else {
								// Final render after all data is loaded
								if (chartInstance) {
									chartInstance.render();
								}
								// Clear loading state
								dataLoadingProgress = {
									loaded: totalPoints,
									total: totalPoints,
									isLoading: false
								};
							}
						};
						
						// Start background loading after a small delay
						setTimeout(processNextChunk, 100);
					}
				} else if (payload.type === 'relative_update') {
					// Handle relative value updates
					console.log('[Relative Update] Received update for', payload.updates.length, 'candles - triggering full redraw');
					processRelativeUpdates(payload.updates);
					// Force full redraw after relative updates
					if (chartInstance) {
						chartInstance.render();
					}
				} else if (payload.type === 'candle') {
					// Handle real-time candle updates
					const openMs = payload.time * 1000;
					
					// Update candle data
					const candlePoint = {
						time: openMs,
						open: payload.open,
						high: payload.high,
						low: payload.low,
						close: payload.close,
						volume: payload.volume
					};
					
					// Update tape speed
					const tapePoint = {
						time: openMs,
						raw: payload.tape_speed_relative || 0
					};
					
					// Check if this is a new candle or update to existing
					if (chartInstance) {
						// updateCandle expects both candle and bands (bands can be null for in-progress)
						chartInstance.updateCandle(candlePoint, null);
						chartInstance.updateTapeSpeed(tapePoint);
						chartInstance.render();
					}
				} else if (payload.type === 'oi') {
					// Handle open interest updates
					const openMs = payload.time * 1000;
					
					if (chartInstance) {
						chartInstance.updatePerpImbalance({
							time: openMs,
							oi: payload.relative,
							oi_actual: payload.value
						});
						chartInstance.render();
					}
				} else if (payload.type === 'premium') {
					// Handle premium updates
					const openMs = payload.time * 1000;
					
					if (chartInstance) {
						chartInstance.updatePremium({
							time: openMs,
							raw: payload.relative,
							premium_actual: payload.value
						});
						chartInstance.render();
					}
				} else if (payload.type === 'imbalance') {
					// Handle perp imbalance updates
					const openMs = payload.time * 1000;
					
					if (chartInstance) {
						chartInstance.updatePerpImbalance({
							time: openMs,
							imb: payload.relative,
							oi: chartInstance.getCurrentOI ? chartInstance.getCurrentOI(openMs) : 50 // Keep existing OI
						});
						chartInstance.render();
					}
				} else if (payload.type === 'bands') {
					// Handle deviation bands updates
					const openMs = payload.time * 1000;
					
					const deviationPoint = {
						time: openMs,
						vwap: payload.vwap,
						outer_upper: payload.outer_upper,
						outer_lower: payload.outer_lower,
						inner_upper: payload.inner_upper,
						inner_lower: payload.inner_lower
					};
					
					if (chartInstance) {
						// Use newBands method which exists in Chart.js
						chartInstance.newBands(deviationPoint);
						chartInstance.render();
					}
				} else if (payload.total_data) {
					// Fallback: Handle old format for backwards compatibility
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
				raw: t.tape.relative_tape_speed || 0
			};

			const perpPoint = {
				time: openMs,
				imb: t.imbalance.relative_perp_imbalance,
				oi: t.imbalance.relative_open_interest,
				oi_actual: t.imbalance.open_interest // actual value for y-axis labels
			};

			const premPoint = {
				time: openMs,
				raw: t.premium.relative_premium,
				premium_actual: t.premium.premium // actual value for y-axis labels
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
					oi: update.relative_open_interest,
					oi_actual: update.open_interest
				});
				
				// Update premium relative value
				chartInstance.updatePremium({
					time: openMs,
					raw: update.relative_premium,
					premium_actual: update.premium
				});
			}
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
			const tapePoint = {
				time: openMs,
				raw: t.tape.relative_tape_speed || 0
			};

			// 1c) perp imbalance panel
			const perpPoint = {
				time: openMs,
				imb: t.imbalance.relative_perp_imbalance,
				oi: t.imbalance.relative_open_interest,
				oi_actual: t.imbalance.open_interest // actual value for y-axis labels
			};

			// 1d) premium panel
			const premPoint = {
				time: openMs,
				raw: t.premium.relative_premium,
				premium_actual: t.premium.premium // actual value for y-axis labels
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
				
				// Initialize with disabled states for better performance
				overlayInstance.setEnabled(crosshairEnabled); // false by default
				chartInstance.setBandsEnabled(deviationBandsEnabled); // false by default
				
				// Force an initial render to make sure everything is initialized
				chartInstance.render();
				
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
			bind:crosshairEnabled
			onCrosshairToggle={(enabled) => {
				if (overlayInstance) {
					overlayInstance.setEnabled(enabled);
				}
			}}
			bind:deviationBandsEnabled
			onDeviationBandsToggle={(enabled) => {
				if (chartInstance) {
					chartInstance.setBandsEnabled(enabled);
				}
			}}
		/>
	</div>
	<div class="chart-area" bind:this={chartContainer}>
		<canvas bind:this={chartCanvas} class="chart-canvas"></canvas>
		<canvas bind:this={overlayCanvas} class="overlay-canvas"></canvas>
		{#if dataLoadingProgress.isLoading}
			<div class="loading-indicator">
				Loading historical data: {Math.round((dataLoadingProgress.loaded / dataLoadingProgress.total) * 100)}%
			</div>
		{/if}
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
	
	.loading-indicator {
		position: absolute;
		top: 10px;
		right: 10px;
		background: rgba(0, 0, 0, 0.8);
		color: #888;
		padding: 5px 10px;
		border-radius: 4px;
		font-size: 12px;
		z-index: 2;
		border: 1px solid #333;
	}
</style>