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

	// Track reconnection attempts
	let reconnectAttempts = 0;
	const maxReconnectAttempts = 5;
	const reconnectDelay = 2000;
	
	// Track the current candle time to know when to create new vs update
	let currentCandleTime = null;
	// Track if we've already received data for current candle to prevent duplicates
	let currentCandleHasOI = false;
	let currentCandleHasPremium = false;
	let currentCandleHasImbalance = false;
	
	// Store min/max ranges for calculating relative values locally
	let relativeRanges = {
		tape_speed: { min: 0, max: 100 },
		open_interest: { min: 89000, max: 90000 },
		perp_imbalance: { max: 1000000 },
		premium: { min: 0.998, max: 1.002 }
	};
	
	// Store raw values for all indicators to enable recalculation when ranges change
	// This fixes the "blocky" rendering issue by ensuring all data points use the same ranges
	// Each entry has: { time, raw_value, ... }
	let rawTapeSpeedData = [];
	let rawOpenInterestData = [];  // For the OI line in perp imbalance panel
	let rawPerpImbalanceData = [];  // For the background color in perp imbalance panel
	let rawPremiumData = [];
	const maxDataPoints = 10080; // Match the chart's max data points (1 week of minute data)
	
	// Batch rendering with requestAnimationFrame - selective rendering for performance
	let renderFlags = {
		chart: false,
		tapeSpeed: false,
		perpImbalance: false,
		premium: false
	};
	
	function scheduleRender(components = ['all']) {
		if (!chartInstance) return;
		
		// Set flags for what needs rendering
		if (components.includes('all')) {
			renderFlags.chart = true;
			renderFlags.tapeSpeed = true;
			renderFlags.perpImbalance = true;
			renderFlags.premium = true;
		} else {
			components.forEach(comp => {
				if (comp in renderFlags) {
					renderFlags[comp] = true;
				}
			});
		}
		
		// Schedule the render
		requestAnimationFrame(() => {
			if (!chartInstance) return;
			
			// Render only what's needed
			if (renderFlags.chart) {
				chartInstance.renderChart();
				renderFlags.chart = false;
			}
			if (renderFlags.tapeSpeed) {
				chartInstance.renderTapeSpeed();
				renderFlags.tapeSpeed = false;
			}
			if (renderFlags.perpImbalance) {
				chartInstance.renderPerpImbalance();
				renderFlags.perpImbalance = false;
			}
			if (renderFlags.premium) {
				chartInstance.renderPremium();
				renderFlags.premium = false;
			}
		});
	}

	// Helper functions to calculate relative values from ranges
	function calculateRelativeTapeSpeed(raw) {
		const { min, max } = relativeRanges.tape_speed;
		if (max <= min) return 50;
		return Math.max(0, Math.min(100, ((raw - min) / (max - min)) * 100));
	}
	
	function calculateRelativeOI(raw) {
		const { min, max } = relativeRanges.open_interest;
		if (max <= min) return 50;
		return Math.max(0, Math.min(100, ((raw - min) / (max - min)) * 100));
	}
	
	function calculateRelativeImbalance(raw) {
		const { max } = relativeRanges.perp_imbalance;
		if (max === 0) return 0;
		return Math.max(-1, Math.min(1, raw / max));
	}
	
	function calculateRelativePremium(raw) {
		const { min, max } = relativeRanges.premium;
		if (max <= min) return 50;
		return Math.max(0, Math.min(100, ((raw - min) / (max - min)) * 100));
	}
	
	// Ensure raw data arrays don't exceed max data points
	function trimRawDataIfNeeded() {
		if (rawTapeSpeedData.length > maxDataPoints) {
			rawTapeSpeedData = rawTapeSpeedData.slice(-maxDataPoints);
		}
		if (rawOpenInterestData.length > maxDataPoints) {
			rawOpenInterestData = rawOpenInterestData.slice(-maxDataPoints);
		}
		if (rawPerpImbalanceData.length > maxDataPoints) {
			rawPerpImbalanceData = rawPerpImbalanceData.slice(-maxDataPoints);
		}
		if (rawPremiumData.length > maxDataPoints) {
			rawPremiumData = rawPremiumData.slice(-maxDataPoints);
		}
	}
	
	// Recalculate all relative values when ranges update
	function recalculateAllIndicators() {
		if (!chartInstance) return;
		
		console.log('[Recalculate] Recalculating all indicators with new ranges');
		
		// Recalculate tape speed data
		const recalcTapeSpeed = rawTapeSpeedData.map(item => ({
			time: item.time,
			raw: calculateRelativeTapeSpeed(item.raw_value)
		}));
		if (recalcTapeSpeed.length > 0) {
			chartInstance.setTapeSpeedData(recalcTapeSpeed);
		}
		
		// Recalculate perp imbalance data (both OI line and imbalance background)
		const recalcPerpImbalance = [];
		for (let i = 0; i < Math.max(rawOpenInterestData.length, rawPerpImbalanceData.length); i++) {
			const oiItem = rawOpenInterestData[i];
			const imbItem = rawPerpImbalanceData[i];
			
			if (oiItem || imbItem) {
				const point = {
					time: oiItem?.time || imbItem?.time
				};
				
				if (oiItem) {
					point.oi = calculateRelativeOI(oiItem.raw_value);
					point.oi_actual = oiItem.raw_value;
				}
				
				if (imbItem) {
					point.imb = calculateRelativeImbalance(imbItem.raw_value);
					point.perp_delta = imbItem.perp_delta;
					point.spot_delta = imbItem.spot_delta;
				}
				
				recalcPerpImbalance.push(point);
			}
		}
		if (recalcPerpImbalance.length > 0) {
			chartInstance.setPerpImbalanceData(recalcPerpImbalance);
		}
		
		// Recalculate premium data
		const recalcPremium = rawPremiumData.map(item => ({
			time: item.time,
			raw: calculateRelativePremium(item.raw_value),
			premium_actual: item.raw_value
		}));
		if (recalcPremium.length > 0) {
			chartInstance.setPremiumData(recalcPremium);
		}
		
		console.log('[Recalculate] Completed recalculation of', {
			tapeSpeed: recalcTapeSpeed.length,
			perpImbalance: recalcPerpImbalance.length,
			premium: recalcPremium.length
		});
	}
	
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
					// Clear raw data arrays for fresh historical load
					rawTapeSpeedData = [];
					rawOpenInterestData = [];
					rawPerpImbalanceData = [];
					rawPremiumData = [];
					
					// First, calculate min/max ranges from historical data
					if (payload.data.length > 0) {
						let tsMin = Infinity, tsMax = -Infinity;
						let oiMin = Infinity, oiMax = -Infinity;
						let imbMax = 0;
						let premMin = Infinity, premMax = -Infinity;
						
						for (const t of payload.data) {
							// Tape speed
							const ts = t.tape.number_of_trades;
							if (ts < tsMin) tsMin = ts;
							if (ts > tsMax) tsMax = ts;
							
							// Open interest
							const oi = t.imbalance.open_interest;
							if (oi < oiMin) oiMin = oi;
							if (oi > oiMax) oiMax = oi;
							
							// Perp imbalance (absolute max)
							const imb = Math.abs(t.imbalance.perp_imbalance);
							if (imb > imbMax) imbMax = imb;
							
							// Premium
							const prem = t.premium.premium;
							if (prem < premMin) premMin = prem;
							if (prem > premMax) premMax = prem;
						}
						
						// Update ranges for local calculation
						relativeRanges = {
							tape_speed: { min: tsMin, max: tsMax },
							open_interest: { min: oiMin, max: oiMax },
							perp_imbalance: { max: imbMax },
							premium: { min: premMin, max: premMax }
						};
						
						console.log('[Historical] Calculated initial ranges from', payload.data.length, 'candles');
					}
					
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
						processHistoricalCandle(historicalData, openMs);
					}
					
					// Trim raw data arrays after loading historical data
					trimRawDataIfNeeded();
					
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
								// Trim raw data arrays after loading all historical data
								trimRawDataIfNeeded();
								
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
				} else if (payload.type === 'relative_ranges') {
					// Update min/max ranges for future calculations only
					// Backend already sends properly calculated relative values with each data point
					// We only need these ranges for calculating relative values during real-time updates
					console.log('[Relative Ranges] Updated ranges for future calculations');
					relativeRanges = payload.ranges;
					// Don't recalculate historical data - backend already did that
					// Only new incoming data will use these ranges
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
					
					// Store raw tape speed value
					const rawTapeSpeed = payload.tape_speed;
					
					// Update tape speed - calculate relative value locally
					const tapePoint = {
						time: openMs,
						raw: calculateRelativeTapeSpeed(rawTapeSpeed)
					};
					
					// Check if this is a new candle or update to existing
					if (chartInstance) {
						if (currentCandleTime !== payload.time) {
							// New candle - create it
							currentCandleTime = payload.time;
							// Reset tracking flags for new candle
							currentCandleHasOI = false;
							currentCandleHasPremium = false;
							currentCandleHasImbalance = false;
							
							// Store raw value for new candle
							rawTapeSpeedData.push({
								time: openMs,
								raw_value: rawTapeSpeed
							});
							trimRawDataIfNeeded();
							
							chartInstance.newCandle(candlePoint);
							chartInstance.newTapeSpeed(tapePoint);
						} else {
							// Update existing candle - update the raw value
							const lastIndex = rawTapeSpeedData.length - 1;
							if (lastIndex >= 0 && rawTapeSpeedData[lastIndex].time === openMs) {
								rawTapeSpeedData[lastIndex].raw_value = rawTapeSpeed;
							}
							
							chartInstance.updateCandle(candlePoint, null);
							chartInstance.updateTapeSpeed(tapePoint);
						}
						// Only render chart and tape speed
						scheduleRender(['chart', 'tapeSpeed']);
					}
				} else if (payload.type === 'oi') {
					// Handle open interest updates
					const openMs = payload.time * 1000;
					const rawOI = payload.value;
					
					if (chartInstance) {
						const perpPoint = {
							time: openMs,
							oi: calculateRelativeOI(rawOI),
							oi_actual: rawOI
						};
						
						if (currentCandleTime !== payload.time) {
							// New candle - add new point
							currentCandleHasOI = true;
							rawOpenInterestData.push({
								time: openMs,
								raw_value: rawOI
							});
							trimRawDataIfNeeded();
							chartInstance.newPerpImbalance(perpPoint);
						} else if (!currentCandleHasOI) {
							// First OI for this candle
							currentCandleHasOI = true;
							rawOpenInterestData.push({
								time: openMs,
								raw_value: rawOI
							});
							trimRawDataIfNeeded();
							chartInstance.newPerpImbalance(perpPoint);
						} else {
							// Update existing OI for this candle
							const lastIndex = rawOpenInterestData.length - 1;
							if (lastIndex >= 0 && rawOpenInterestData[lastIndex].time === openMs) {
								rawOpenInterestData[lastIndex].raw_value = rawOI;
							}
							chartInstance.updatePerpImbalance(perpPoint);
						}
						// Only render perp imbalance panel
						scheduleRender(['perpImbalance']);
					}
				} else if (payload.type === 'premium') {
					// Handle premium updates
					const openMs = payload.time * 1000;
					const rawPremium = payload.value;
					
					if (chartInstance) {
						const premPoint = {
							time: openMs,
							raw: calculateRelativePremium(rawPremium),
							premium_actual: rawPremium
						};
						
						if (currentCandleTime !== payload.time) {
							// New candle - add new point
							currentCandleHasPremium = true;
							rawPremiumData.push({
								time: openMs,
								raw_value: rawPremium
							});
							trimRawDataIfNeeded();
							chartInstance.newPremium(premPoint);
						} else if (!currentCandleHasPremium) {
							// First premium for this candle
							currentCandleHasPremium = true;
							rawPremiumData.push({
								time: openMs,
								raw_value: rawPremium
							});
							trimRawDataIfNeeded();
							chartInstance.newPremium(premPoint);
						} else {
							// Update existing premium for this candle
							const lastIndex = rawPremiumData.length - 1;
							if (lastIndex >= 0 && rawPremiumData[lastIndex].time === openMs) {
								rawPremiumData[lastIndex].raw_value = rawPremium;
							}
							chartInstance.updatePremium(premPoint);
						}
						// Only render premium panel
						scheduleRender(['premium']);
					}
				} else if (payload.type === 'imbalance') {
					// Handle perp imbalance updates
					const openMs = payload.time * 1000;
					const rawImbalance = payload.value;
					
					if (chartInstance) {
						const imbPoint = {
							time: openMs,
							imb: calculateRelativeImbalance(rawImbalance),
							perp_delta: payload.perp_delta,
							spot_delta: payload.spot_delta
						};
						
						// Note: imbalance updates need to preserve OI value
						if (currentCandleTime !== payload.time) {
							// New candle - add new point
							currentCandleHasImbalance = true;
							rawPerpImbalanceData.push({
								time: openMs,
								raw_value: rawImbalance,
								perp_delta: payload.perp_delta,
								spot_delta: payload.spot_delta
							});
							trimRawDataIfNeeded();
							chartInstance.newPerpImbalance(imbPoint);
						} else if (!currentCandleHasImbalance) {
							// First imbalance for this candle
							currentCandleHasImbalance = true;
							rawPerpImbalanceData.push({
								time: openMs,
								raw_value: rawImbalance,
								perp_delta: payload.perp_delta,
								spot_delta: payload.spot_delta
							});
							trimRawDataIfNeeded();
							chartInstance.newPerpImbalance(imbPoint);
						} else {
							// Update existing imbalance for this candle
							const lastIndex = rawPerpImbalanceData.length - 1;
							if (lastIndex >= 0 && rawPerpImbalanceData[lastIndex].time === openMs) {
								rawPerpImbalanceData[lastIndex].raw_value = rawImbalance;
								rawPerpImbalanceData[lastIndex].perp_delta = payload.perp_delta;
								rawPerpImbalanceData[lastIndex].spot_delta = payload.spot_delta;
							}
							chartInstance.updatePerpImbalance(imbPoint);
						}
						// Only render perp imbalance panel
						scheduleRender(['perpImbalance']);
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
						// Only render the main chart (bands are on main chart)
						scheduleRender(['chart']);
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
			// Store raw values for recalculation
			rawTapeSpeedData.push({
				time: openMs,
				raw_value: t.tape.number_of_trades
			});
			
			rawOpenInterestData.push({
				time: openMs,
				raw_value: t.imbalance.open_interest
			});
			
			rawPerpImbalanceData.push({
				time: openMs,
				raw_value: t.imbalance.perp_imbalance,
				perp_delta: t.imbalance.perp_delta || 0,
				spot_delta: t.imbalance.spot_delta || 0
			});
			
			rawPremiumData.push({
				time: openMs,
				raw_value: t.premium.premium
			});
			
			// Prepare data points for historical candle
			const candlePoint = {
				time: openMs,
				open: t.candle.open,
				high: t.candle.high,
				low: t.candle.low,
				close: t.candle.close,
				volume: t.candle.volume
			};

			// Calculate relative values locally from raw values
			const tapePoint = {
				time: openMs,
				raw: calculateRelativeTapeSpeed(t.tape.number_of_trades)
			};

			const perpPoint = {
				time: openMs,
				imb: calculateRelativeImbalance(t.imbalance.perp_imbalance),
				oi: calculateRelativeOI(t.imbalance.open_interest),
				oi_actual: t.imbalance.open_interest // actual value for y-axis labels
			};

			const premPoint = {
				time: openMs,
				raw: calculateRelativePremium(t.premium.premium),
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
	let onResize, onMouseMove;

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