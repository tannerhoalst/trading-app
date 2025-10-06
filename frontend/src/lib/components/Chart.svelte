<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartRendererV2 } from '$lib/trading-charts/ChartRendererV2.js';
	import { OverlayCanvasV2 } from '$lib/trading-charts/OverlayCanvasV2.js';
	import ChartHeader from './ChartHeader.svelte';
	import { getWebSocketUrl } from '$lib/config.js';
	import { aggregateCandles, getDefaultVisibleBars } from '$lib/utils/timeframeAggregator.js';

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
	let tpoEnabled = false;  // TPO chart disabled by default
	let volumeProfileEnabled = false;  // Volume Profile disabled by default
	let monteCarloEnabled = false;  // Monte Carlo paths disabled by default
	let probabilityConeEnabled = false;  // Probability cone disabled by default
	let stochasticDashboardEnabled = false;  // Stochastic dashboard disabled by default
	let currentTimeframe = '1m';  // Current selected timeframe
	let minuteData = [];  // Store all 1-minute candle data

	// Track reconnection attempts
	let reconnectAttempts = 0;
	const maxReconnectAttempts = 5;
	const reconnectDelay = 2000;
	
	// Track the current candle time to know when to create new vs update
	const debugLog = (...args) => {
		if (typeof import.meta !== 'undefined' && import.meta.env.MODE === 'development') {
			console.debug(...args);
		}
	};

	let currentCandleTimeMs = null;
	// Track if we've already received data for current candle to prevent duplicates
	let currentCandleHasOI = false;
	let currentCandleHasPremium = false;
	let currentCandleHasImbalance = false;
	
	// Batch indicator updates for the same timestamp
	let pendingIndicatorUpdates = new Map(); // time -> {indicatorName: value}
	let indicatorBatchTimer = null;
	
	// Store min/max ranges for calculating relative values locally
	let relativeRanges = {
		tape_speed: { min: 0, max: 100 },
		open_interest: { min: 89000, max: 90000 },
		perp_imbalance: { max: 1000000 },
		premium: { min: 0.998, max: 1.002 }
	};
	
	// Store raw values for all indicators - we'll calculate relatives on-demand for visible data only
	// This improves performance by avoiding recalculation of thousands of points
	let rawIndicatorData = {
		tapeSpeed: new Map(),      // time -> raw_value
		openInterest: new Map(),   // time -> raw_value
		perpImbalance: new Map(),  // time -> {raw_value, perp_delta, spot_delta}
		premium: new Map()         // time -> raw_value
	};
	const maxDataPoints = 10080; // Match the chart's max data points (1 week of minute data)
	
	// Cache for calculated relative values to avoid recalculating every frame
	let relativeCache = {
		tapeSpeed: new Map(),
		openInterest: new Map(),
		perpImbalance: new Map(),
		premium: new Map(),
		lastRanges: null  // Track when ranges change to invalidate cache
	};
	
	// Removed scheduleRender and renderFlags - ChartCanvasV2 handles unified rendering

	// Calculate relative values with caching
	function calculateRelativeTapeSpeed(time, raw) {
		// Check cache first
		if (relativeCache.tapeSpeed.has(time) && 
		    JSON.stringify(relativeRanges.tape_speed) === JSON.stringify(relativeCache.lastRanges?.tape_speed)) {
			return relativeCache.tapeSpeed.get(time);
		}
		
		const { min, max } = relativeRanges.tape_speed;
		const value = (max <= min) ? 50 : Math.max(0, Math.min(100, ((raw - min) / (max - min)) * 100));
		relativeCache.tapeSpeed.set(time, value);
		return value;
	}
	
	function calculateRelativeOI(time, raw) {
		if (relativeCache.openInterest.has(time) && 
		    JSON.stringify(relativeRanges.open_interest) === JSON.stringify(relativeCache.lastRanges?.open_interest)) {
			return relativeCache.openInterest.get(time);
		}
		
		const { min, max } = relativeRanges.open_interest;
		const value = (max <= min) ? 50 : Math.max(0, Math.min(100, ((raw - min) / (max - min)) * 100));
		relativeCache.openInterest.set(time, value);
		return value;
	}
	
	function calculateRelativeImbalance(time, raw) {
		if (relativeCache.perpImbalance.has(time) && 
		    JSON.stringify(relativeRanges.perp_imbalance) === JSON.stringify(relativeCache.lastRanges?.perp_imbalance)) {
			return relativeCache.perpImbalance.get(time);
		}
		
	const max = relativeRanges?.perp_imbalance?.max ?? relativeRanges?.perp_imbalance?.absolute_max ?? 0;
	const value = max === 0 ? 0 : Math.max(-1, Math.min(1, raw / max));
		relativeCache.perpImbalance.set(time, value);
		return value;
	}
	
	function calculateRelativePremium(time, raw) {
		if (relativeCache.premium.has(time) && 
		    JSON.stringify(relativeRanges.premium) === JSON.stringify(relativeCache.lastRanges?.premium)) {
			return relativeCache.premium.get(time);
		}
		
		const { min, max } = relativeRanges.premium;
		const value = (max <= min) ? 50 : Math.max(0, Math.min(100, ((raw - min) / (max - min)) * 100));
		relativeCache.premium.set(time, value);
		return value;
	}
	
	// Get visible data points based on current viewport
	function getVisibleDataForIndicator(indicatorMap, startTime, endTime) {
		const visible = [];
		for (const [time, value] of indicatorMap) {
			if (time >= startTime && time <= endTime) {
				visible.push({ time, value });
			}
		}
		return visible;
	}
	
	// Ensure raw data maps don't exceed max data points
	function trimRawDataIfNeeded() {
		// Convert to sorted arrays, trim, and rebuild maps
		for (const [key, map] of Object.entries(rawIndicatorData)) {
			if (map.size > maxDataPoints) {
				const sorted = Array.from(map.entries())
					.sort((a, b) => a[0] - b[0])
					.slice(-maxDataPoints);
			rawIndicatorData[key] = new Map(sorted);
			}
		}
	}

	function trimMinuteDataIfNeeded() {
		if (minuteData.length > maxDataPoints) {
			minuteData.splice(0, minuteData.length - maxDataPoints);
		}
	}
	
	// Clear cache when ranges change
	function invalidateRelativeCache() {
		relativeCache.tapeSpeed.clear();
		relativeCache.openInterest.clear();
		relativeCache.perpImbalance.clear();
		relativeCache.premium.clear();
	}
	
	// Function to fill gaps in historical data
	function fillHistoricalGaps(data) {
		if (!data || data.length < 2) return data;
		
		debugLog('[fillHistoricalGaps] Input data length:', data.length);
		debugLog('[fillHistoricalGaps] First candle time:', data[0].candle_open_time, 'date:', new Date(data[0].candle_open_time * 1000).toISOString());
		debugLog('[fillHistoricalGaps] Last candle time:', data[data.length-1].candle_open_time, 'date:', new Date(data[data.length-1].candle_open_time * 1000).toISOString());
		
		const filled = [];
		const sorted = [...data].sort((a, b) => a.candle_open_time - b.candle_open_time);
		
		let lastCandle = sorted[0];
		filled.push(lastCandle);
		
		let totalGapsFilled = 0;
		const gapDetails = [];
		
		for (let i = 1; i < sorted.length; i++) {
			const currentCandle = sorted[i];
			const timeDiff = currentCandle.candle_open_time - lastCandle.candle_open_time;
			
			// If gap is more than 90 seconds (1.5 minutes), fill with placeholder candles
			// We use 90 seconds to account for small delays but still fill actual gaps
			if (timeDiff > 90) {
				const gapsToFill = Math.floor(timeDiff / 60) - 1;
				totalGapsFilled += gapsToFill;
				
				if (i < 10) { // Log first few gaps for debugging
					gapDetails.push({
						from: new Date(lastCandle.candle_open_time * 1000).toISOString(),
						to: new Date(currentCandle.candle_open_time * 1000).toISOString(),
						gapMinutes: timeDiff / 60,
						filledCount: gapsToFill
					});
				}
				
				for (let j = 1; j <= gapsToFill; j++) {
					const gapTime = lastCandle.candle_open_time + (j * 60);
					// Create placeholder with previous close as OHLC
					const placeholder = {
						...lastCandle,
						candle_open_time: gapTime,
						current_time: gapTime * 1000,
						candle: {
							open: lastCandle.candle.close,
							high: lastCandle.candle.close,
							low: lastCandle.candle.close,
							close: lastCandle.candle.close,
							spot_close: lastCandle.candle.spot_close || lastCandle.candle.close,
							volume: 0
						},
						tape: {
							number_of_trades: 0,
							relative_tape_speed: 0
						},
						isPlaceholder: true
					};
					filled.push(placeholder);
				}
			}
			
			filled.push(currentCandle);
			lastCandle = currentCandle;
		}
		
		debugLog(`[fillHistoricalGaps] Filled ${totalGapsFilled} gaps in historical data (${data.length} -> ${filled.length} candles)`);
		if (gapDetails.length > 0) {
			debugLog('[fillHistoricalGaps] Gap details:', JSON.stringify(gapDetails, null, 2));
		}
		return filled;
	}
	
	// Batch indicator updates to reduce renders
	function batchIndicatorUpdate(time, indicatorName, value) {
		// Get or create update batch for this timestamp
		if (!pendingIndicatorUpdates.has(time)) {
			pendingIndicatorUpdates.set(time, {});
		}
		pendingIndicatorUpdates.get(time)[indicatorName] = value;
		
		// Clear existing timer
		if (indicatorBatchTimer) {
			clearTimeout(indicatorBatchTimer);
		}
		
		// Schedule batch update - wait 5ms for other updates to arrive
		indicatorBatchTimer = setTimeout(() => {
			flushIndicatorBatch();
		}, 5);
	}
	
	function flushIndicatorBatch() {
		if (!chartInstance || pendingIndicatorUpdates.size === 0) return;
		
		// Process all pending updates
		for (const [time, indicators] of pendingIndicatorUpdates) {
			// Use batch update method if multiple indicators for same time
			if (Object.keys(indicators).length > 1) {
				chartInstance.updateIndicators(time, indicators);
			} else {
				// Single indicator update
				const [name, value] = Object.entries(indicators)[0];
				chartInstance.updateIndicator(time, name, value);
			}
		}
		
		// Clear pending updates
		pendingIndicatorUpdates.clear();
		indicatorBatchTimer = null;
	}
	
	// Removed updateVisibleIndicators - ChartCanvasV2 handles viewport culling internally
	
	// Handle timeframe change
	function handleTimeframeChange(newTimeframe) {
		debugLog(`[Chart] handleTimeframeChange called with:`, newTimeframe, 'current:', currentTimeframe, 'chartInstance:', !!chartInstance);
		if (!chartInstance) {
			console.warn('[Chart] Cannot change timeframe - chart not initialized');
			return;
		}
		
		debugLog(`[Timeframe] Switching from ${currentTimeframe} to ${newTimeframe}`);
		currentTimeframe = newTimeframe;
		
		// Clear current chart data
		chartInstance.clearData();
		
		// Aggregate minute data to new timeframe
		debugLog(`[Timeframe] minuteData available:`, minuteData.length, 'candles');
		if (minuteData.length === 0) {
			console.warn('[Timeframe] No minute data available yet - wait for data to load first');
			return;
		}
		if (minuteData.length > 0) {
			const aggregatedData = aggregateCandles(minuteData, newTimeframe);
			debugLog(`[Timeframe] Aggregated ${minuteData.length} 1m candles to ${aggregatedData.length} ${newTimeframe} candles`);
			
			// Add aggregated data to chart
			chartInstance.addData(aggregatedData);
			debugLog(`[Timeframe] Added ${aggregatedData.length} candles to chart`);
			
			// Update default visible bars for the timeframe
			const visibleBars = getDefaultVisibleBars(newTimeframe);
			chartInstance.setVisibleBars(visibleBars);
			debugLog(`[Timeframe] Set visible bars to ${visibleBars}`);
			
			// Force render to display new data
			chartInstance.forceRender();
			debugLog(`[Timeframe] Forced render complete`);
		}
	}
	
	function initializeWebSocket() {
		// Close any existing connection
		if (socket) {
			socket.close();
			socket = null;
		}
		
		connectionStatus = 'connecting';
		const wsUrl = getWebSocketUrl();
		debugLog('[WebSocket] Attempting to connect to:', wsUrl);
		
		try {
			socket = new WebSocket(wsUrl);
		} catch (error) {
			console.error('[WebSocket] Failed to create WebSocket:', error);
			connectionStatus = 'error';
			return;
		}
		
		socket.onopen = () => {
			debugLog('[WebSocket] Connected successfully');
			connectionStatus = 'connected';
			reconnectAttempts = 0;
		};
		
		socket.onmessage = (event) => {
			try {
				const payload = JSON.parse(event.data);
				// Log only important messages
				if (payload.type === 'historical') {
				}
				
				// Check message type
				if (payload.type === 'historical') {
					// Clear raw data arrays for fresh historical load
					// Clear all raw data maps
					rawIndicatorData.tapeSpeed.clear();
					rawIndicatorData.openInterest.clear();
					rawIndicatorData.perpImbalance.clear();
					rawIndicatorData.premium.clear();
					
					// Clear minute data store
					minuteData = [];
					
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
					
					// Load historical data using the new clean API
					if (chartInstance) {
						// Fill gaps to create continuous chart
						const filledData = fillHistoricalGaps(initialData);
						
						// Convert historical data to bars
						debugLog('[Chart] Converting', filledData.length, 'data items to bars');
						const bars = filledData.map((historicalData, idx) => {
							const openMs = historicalData.candle_open_time * 1000;
							
							if (idx < 5) { // Log first few conversions
								debugLog('[Chart] Bar', idx, '- time (seconds):', historicalData.candle_open_time, 
									'-> time (ms):', openMs, 
									'-> date:', new Date(openMs).toISOString());
							}
							
							// Store raw values for relative calculations
							rawIndicatorData.tapeSpeed.set(openMs, historicalData.tape.number_of_trades);
							rawIndicatorData.openInterest.set(openMs, historicalData.imbalance.open_interest);
							rawIndicatorData.perpImbalance.set(openMs, {
								raw_value: historicalData.imbalance.perp_imbalance,
								perp_delta: historicalData.imbalance.perp_volume_delta ?? historicalData.imbalance.perp_delta ?? 0,
								spot_delta: historicalData.imbalance.spot_volume_delta ?? historicalData.imbalance.spot_delta ?? 0
							});
							rawIndicatorData.premium.set(openMs, historicalData.premium.premium);
							
							return {
								time: openMs,
								open: historicalData.candle.open,
								high: historicalData.candle.high,
								low: historicalData.candle.low,
								close: historicalData.candle.close,
								volume: historicalData.candle.volume,
								tapeSpeed: historicalData.tape.number_of_trades,  // Raw count
								openInterest: historicalData.imbalance.open_interest || 0,  // Default to 0 if missing
								perpImbalance: historicalData.imbalance.perp_imbalance || 0,  // Default to 0 if missing
								relativePerpImbalance: historicalData.imbalance.relative_perp_imbalance || 0,  // Normalized -1 to 1
								premium: historicalData.premium.premium || null,  // Don't default, use null if missing
								// Bands data
								vwap: historicalData.bands?.vwap,
								upperBand: historicalData.bands?.outer_upper,
								lowerBand: historicalData.bands?.outer_lower,
								innerUpperBand: historicalData.bands?.inner_upper,
								innerLowerBand: historicalData.bands?.inner_lower
							};
						});
						
						// Store 1-minute data
						minuteData.push(...bars);
						trimMinuteDataIfNeeded();
						
						// Aggregate to current timeframe if not 1m
						const dataToAdd = currentTimeframe === '1m' 
							? bars 
							: aggregateCandles(bars, currentTimeframe);
						
						// Add data to chart
						chartInstance.addData(dataToAdd);
					}
					
					// Trim raw data arrays after loading historical data
					trimRawDataIfNeeded();
					
					// Force immediate render after initial batch for instant display
					if (chartInstance) {
						chartInstance.forceRender();
					}
					
					// Load remaining data in background if there's more
					if (totalPoints > initialBatch) {
						const remainingData = allData.slice(0, -initialBatch);
						const chunkSize = 500; // Process 500 points at a time
						let currentIndex = 0;
						let totalLoaded = initialBatch;
						
						const processNextChunk = () => {
							const chunk = remainingData.slice(currentIndex, currentIndex + chunkSize);
							
							// Load additional historical data
							if (chartInstance) {
								// Convert chunk to bars
								const chunkBars = chunk.map(historicalData => {
									const openMs = historicalData.candle_open_time * 1000;
									
									// Store raw values for relative calculations
									rawIndicatorData.tapeSpeed.set(openMs, historicalData.tape.number_of_trades);
									rawIndicatorData.openInterest.set(openMs, historicalData.imbalance.open_interest);
									rawIndicatorData.perpImbalance.set(openMs, {
										raw_value: historicalData.imbalance.perp_imbalance,
										perp_delta: historicalData.imbalance.perp_delta ?? historicalData.imbalance.perp_volume_delta ?? 0,
										spot_delta: historicalData.imbalance.spot_delta ?? historicalData.imbalance.spot_volume_delta ?? 0
									});
									rawIndicatorData.premium.set(openMs, historicalData.premium.premium);
									
									return {
										time: openMs,
										open: historicalData.candle.open,
										high: historicalData.candle.high,
										low: historicalData.candle.low,
										close: historicalData.candle.close,
										volume: historicalData.candle.volume,
										tapeSpeed: historicalData.tape.number_of_trades,  // Raw count
										openInterest: historicalData.imbalance.open_interest,  // Raw OI value
										perpImbalance: historicalData.imbalance.perp_imbalance,  // Raw imbalance value
										relativePerpImbalance: historicalData.imbalance.relative_perp_imbalance || 0,  // Normalized -1 to 1
										premium: historicalData.premium.premium || null,  // Raw premium value, null if missing
										// Bands data
										vwap: historicalData.bands?.vwap,
										upperBand: historicalData.bands?.outer_upper,
										lowerBand: historicalData.bands?.outer_lower,
										innerUpperBand: historicalData.bands?.inner_upper,
										innerLowerBand: historicalData.bands?.inner_lower
									};
								});
								
									// Store 1-minute data
									minuteData.push(...chunkBars);
									trimMinuteDataIfNeeded();
								
								// Aggregate to current timeframe if not 1m
								const dataToAdd = currentTimeframe === '1m' 
									? chunkBars 
									: aggregateCandles(chunkBars, currentTimeframe);
								
								// Add aggregated data to chart
								for (const bar of dataToAdd) {
									chartInstance.addData(bar);
								}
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
								
								// Force immediate render after all data is loaded
								if (chartInstance) {
									chartInstance.forceRender();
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
					// Update ranges silently
					const oldRanges = { ...relativeRanges };
					relativeRanges = payload.ranges;
					
					// Clear cache if ranges actually changed
					if (JSON.stringify(oldRanges) !== JSON.stringify(relativeRanges)) {
						invalidateRelativeCache();
						relativeCache.lastRanges = { ...relativeRanges };
						
						// TODO: Only recalculate visible data when viewport methods are added to Chart.js
						// For now, we just use the improved caching which still helps performance
						// if (chartInstance && chartInstance.getViewport) {
						// 	const viewport = chartInstance.getViewport();
						// 	if (viewport) {
						// 		updateVisibleIndicators(viewport.startTime, viewport.endTime);
						// 	}
						// }
					}
				} else if (payload.type === 'candle') {
					// Handle real-time candle updates
					const openMs = payload.time * 1000;
					
					// Store raw tape speed value for relative calculations
					const rawTapeSpeed = payload.tape_speed;
					rawIndicatorData.tapeSpeed.set(openMs, rawTapeSpeed);
					
					// Update chart with new candle data
					if (chartInstance) {
						const candleData = {
							time: openMs,
							open: payload.open,
							high: payload.high,
							low: payload.low,
							close: payload.close,
							volume: payload.volume,
							tapeSpeed: rawTapeSpeed,
							perpImbalance: 0,
							relativePerpImbalance: 0
						};
						
					if (currentCandleTimeMs !== openMs) {
						// New candle
						currentCandleTimeMs = openMs;
							// Reset tracking flags for new candle
							currentCandleHasOI = false;
							currentCandleHasPremium = false;
							currentCandleHasImbalance = false;
							
							trimRawDataIfNeeded();
							
							// Add to minute data store
							minuteData.push(candleData);
							trimMinuteDataIfNeeded();
							
							// For higher timeframes, check if we need to create a new candle or update existing
							if (currentTimeframe !== '1m') {
								const aggregated = aggregateCandles([candleData], currentTimeframe);
								if (aggregated.length > 0) {
									// Check if this belongs to an existing aggregated candle
									const lastCandles = minuteData.slice(-60); // Get last hour of data
									const recentAggregated = aggregateCandles(lastCandles, currentTimeframe);
									if (recentAggregated.length > 0) {
										const latestAgg = recentAggregated[recentAggregated.length - 1];
										chartInstance.updateCandle(latestAgg);
									}
								}
							} else {
								// For 1m timeframe, add directly
								chartInstance.addData(candleData);
							}
						} else {
							// Update existing candle in minute data
							const existingIndex = minuteData.findIndex(c => c.time === openMs);
							if (existingIndex >= 0) {
								minuteData[existingIndex] = { ...minuteData[existingIndex], ...candleData };
							}
							
							// Update chart
							if (currentTimeframe === '1m') {
								chartInstance.updateCandle(candleData);
								batchIndicatorUpdate(openMs, 'tapeSpeed', rawTapeSpeed);
							} else {
								// For higher timeframes, re-aggregate recent data
								const lastCandles = minuteData.slice(-60); // Get last hour of data
								const recentAggregated = aggregateCandles(lastCandles, currentTimeframe);
								if (recentAggregated.length > 0) {
									const latestAgg = recentAggregated[recentAggregated.length - 1];
									chartInstance.updateCandle(latestAgg);
								}
							}
						}
					}
				} else if (payload.type === 'oi') {
					// Handle open interest updates
					
					// Backend sends time in milliseconds
					const openMs = payload.time;
					const rawOI = payload.value;
					
					// Store raw value for relative calculations
					rawIndicatorData.openInterest.set(openMs, rawOI);
					
					// Update minute data store
					const minuteIndex = minuteData.findIndex(c => c.time === openMs);
					if (minuteIndex >= 0) {
						minuteData[minuteIndex].openInterest = rawOI;
					}
					
					if (chartInstance) {
						// For live updates, OI often comes after the candle with the same timestamp
						// So we should accept OI updates for the current candle OR recent past candles
						if (currentCandleTimeMs && openMs < currentCandleTimeMs - 300000) {
							// Ignore OI updates that are more than 5 minutes old (300000ms)
							return;
						}
						
						if (!currentCandleHasOI || openMs === currentCandleTimeMs) {
							currentCandleHasOI = true;
						}
						
						trimRawDataIfNeeded();
						
						// For higher timeframes, re-aggregate to get the correct value
						if (currentTimeframe !== '1m') {
							const lastCandles = minuteData.slice(-60);
							const recentAggregated = aggregateCandles(lastCandles, currentTimeframe);
							if (recentAggregated.length > 0) {
								const latestAgg = recentAggregated[recentAggregated.length - 1];
								batchIndicatorUpdate(latestAgg.time, 'openInterest', latestAgg.openInterest);
							}
						} else {
							// Batch update indicator value with actual OI
							batchIndicatorUpdate(openMs, 'openInterest', rawOI);
						}
					}
				} else if (payload.type === 'premium') {
					// Handle premium updates
					// Backend sends time in seconds, convert to milliseconds
					const openMs = payload.time * 1000;
					const rawPremium = payload.value;
					
					// Store raw value for relative calculations
					rawIndicatorData.premium.set(openMs, rawPremium);
					
					// Update minute data store
					const minuteIndex = minuteData.findIndex(c => c.time === openMs);
					if (minuteIndex >= 0) {
						minuteData[minuteIndex].premium = rawPremium;
					}
					
					if (chartInstance) {
						// For live updates, premium often comes after the candle with the same timestamp
						// So we should accept premium updates for the current candle OR recent past candles
						if (currentCandleTimeMs && openMs < currentCandleTimeMs - 300000) {
							// Ignore premium updates that are more than 5 minutes old
							return;
						}
						
						if (!currentCandleHasPremium || openMs === currentCandleTimeMs) {
							currentCandleHasPremium = true;
						}
						
						trimRawDataIfNeeded();
						
						// For higher timeframes, re-aggregate to get the correct value
						if (currentTimeframe !== '1m') {
							const lastCandles = minuteData.slice(-60);
							const recentAggregated = aggregateCandles(lastCandles, currentTimeframe);
							if (recentAggregated.length > 0) {
								const latestAgg = recentAggregated[recentAggregated.length - 1];
								batchIndicatorUpdate(latestAgg.time, 'premium', latestAgg.premium);
							}
						} else {
							// Batch update indicator value with actual decimal
							batchIndicatorUpdate(openMs, 'premium', rawPremium);
						}
					}
				} else if (payload.type === 'imbalance') {
					// Handle perp imbalance updates
					// Backend sends time in seconds, convert to milliseconds
					const openMs = payload.time * 1000;
					const rawImbalance = payload.value;
					
					// Store raw value for relative calculations
					rawIndicatorData.perpImbalance.set(openMs, {
						raw_value: rawImbalance,
						perp_delta: payload.perp_delta ?? payload.perp_volume_delta ?? 0,
						spot_delta: payload.spot_delta ?? payload.spot_volume_delta ?? 0
					});
					
					// Calculate relative perp imbalance using the global ranges
					const maxAbs = relativeRanges?.perp_imbalance?.max ?? relativeRanges?.perp_imbalance?.absolute_max ?? 0;
					let relativeImbalance = 0;
					if (maxAbs > 0) {
						relativeImbalance = rawImbalance / maxAbs;
						// Clamp to -1 to 1
						relativeImbalance = Math.max(-1, Math.min(1, relativeImbalance));
					}
					
					// Update minute data store with both raw and relative values
					const minuteIndex = minuteData.findIndex(c => c.time === openMs);
					if (minuteIndex >= 0) {
						minuteData[minuteIndex].perpImbalance = rawImbalance;
						minuteData[minuteIndex].relativePerpImbalance = relativeImbalance;
					}
					
					if (chartInstance) {
						// For live updates, imbalance often comes after the candle with the same timestamp
						// So we should accept imbalance updates for the current candle OR recent past candles
						if (currentCandleTimeMs && openMs < currentCandleTimeMs - 300000) {
							// Ignore imbalance updates that are more than 5 minutes old
							return;
						}
						
						if (!currentCandleHasImbalance || openMs === currentCandleTimeMs) {
							currentCandleHasImbalance = true;
						}
						
						trimRawDataIfNeeded();
						
						// For higher timeframes, re-aggregate to get the correct value
						if (currentTimeframe !== '1m') {
							const lastCandles = minuteData.slice(-60);
							const recentAggregated = aggregateCandles(lastCandles, currentTimeframe);
							if (recentAggregated.length > 0) {
								const latestAgg = recentAggregated[recentAggregated.length - 1];
								batchIndicatorUpdate(latestAgg.time, 'perpImbalance', latestAgg.perpImbalance);
							}
						} else {
							// Batch update indicator value with actual imbalance
							batchIndicatorUpdate(openMs, 'perpImbalance', rawImbalance);
						}
					}
				} else if (payload.type === 'tape_speed') {
					// Handle tape speed updates (sent with every perp trade)
					
					// Backend sends time in seconds, convert to milliseconds
					const openMs = payload.time * 1000;
					const rawTapeSpeed = payload.value;
					
					// Store raw value for relative calculations
					rawIndicatorData.tapeSpeed.set(openMs, rawTapeSpeed);
					
					if (chartInstance) {
						// For live updates, accept tape speed for current candle
						if (currentCandleTimeMs && openMs < currentCandleTimeMs - 300000) {
							// Ignore tape speed updates that are more than 5 minutes old
							return;
						}
						
						trimRawDataIfNeeded();
						
						// Pass raw tape speed directly - let the indicator handle scaling
						
						// Update indicator value with raw tape speed
						batchIndicatorUpdate(openMs, 'tapeSpeed', rawTapeSpeed);
					}
				} else if (payload.type === 'bands') {
					// Handle deviation bands updates
					// Backend sends time in seconds, convert to milliseconds
					const openMs = payload.time * 1000;
					
					if (chartInstance) {
						// Validate time against current candle
						if (currentCandleTimeMs && openMs > currentCandleTimeMs) {
							return;
						}
						
						// Batch update all bands values at once
						batchIndicatorUpdate(openMs, 'vwap', payload.vwap);
						batchIndicatorUpdate(openMs, 'upperBand', payload.outer_upper);
						batchIndicatorUpdate(openMs, 'lowerBand', payload.outer_lower);
						batchIndicatorUpdate(openMs, 'innerUpperBand', payload.inner_upper);
						batchIndicatorUpdate(openMs, 'innerLowerBand', payload.inner_lower);
					}
				} else if (payload.type === 'TpoUpdate' || payload.type === 'tpo') {
					// Handle TPO profile updates
					if (chartInstance && tpoEnabled) {
						debugLog('[WebSocket] TPO update received:', payload);
						chartInstance.updateTPO(payload);
					}
				} else if (payload.type === 'TpoFullProfile' || payload.type === 'tpo_full') {
					// Handle full TPO profile data
					if (chartInstance && tpoEnabled) {
						debugLog('[WebSocket] Full TPO profile received:', payload);
						chartInstance.updateTPOFullProfile(payload);
					}
				} else if (payload.type === 'VolumeProfileUpdate' || payload.type === 'volume_profile') {
					// Handle Volume Profile updates
					if (chartInstance && volumeProfileEnabled) {
						debugLog('[WebSocket] Volume Profile update received:', payload);
						chartInstance.updateVolumeProfile(payload);
					}
				} else if (payload.type === 'VolumeProfileFull' || payload.type === 'volume_profile_full') {
					// Handle full Volume Profile data
					if (chartInstance && volumeProfileEnabled) {
						debugLog('[WebSocket] Full Volume Profile received:', payload);
						chartInstance.updateVolumeProfileFull(payload);
					}
				} else if (payload.type === 'StochasticUpdate') {
					// Handle stochastic model update
					if (chartInstance) {
						debugLog('[WebSocket] Stochastic update received:', payload);
						
						// Update Monte Carlo paths
						if (monteCarloEnabled) {
							chartInstance.updateMonteCarloPaths(payload);
						}
						
						// Update probability cone
						if (probabilityConeEnabled) {
							chartInstance.updateProbabilityCone(payload);
						}
						
						// Update stochastic parameters dashboard
						if (stochasticDashboardEnabled) {
							chartInstance.updateStochasticParameters(payload);
						}
					}
				}
			} catch (error) {
				console.error('Error processing WebSocket data:', error);
			}
		};
		
		socket.onerror = (error) => {
			console.error('[WebSocket] Error:', error);
			console.error('[WebSocket] ReadyState:', socket.readyState);
			connectionStatus = 'error';
		};
		
		socket.onclose = (event) => {
			debugLog('[WebSocket] Connection closed. Code:', event.code, 'Reason:', event.reason);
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

	// Removed processHistoricalCandle - handled directly in WebSocket message handler with unified model
	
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
			chartInstance.resize(width, height);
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
			
			// Get the actual dimensions after resize
			const rect = chartContainer.getBoundingClientRect();
			const width = Math.floor(rect.width);
			const height = Math.floor(rect.height);
			
			try {
				debugLog('[Chart] Creating ChartRendererV2 with dimensions:', width, 'x', height);
				// Create chart with TradingView-like architecture
				chartInstance = new ChartRendererV2(chartCanvas, {
					width: width,
					height: height,
					candleStyle: 'candles',  // Options: 'candles', 'hollow', 'bars', 'line'
					candleUpColor: '#26a69a',  // Professional TradingView green
					candleDownColor: '#ef5350',  // Professional TradingView red
					wickUpColor: '#26a69a',
					wickDownColor: '#ef5350',
					rightMargin: 80, // Increased for better label visibility
					tapeSpeedColor: '#FFFFFF',
					tapeSpeedWidth: 1,
					imbalanceLineColor: '#FFFFFF',
					imbalanceLineWidth: 1,
					premiumUpColor: '#651319',
					premiumDownColor: '#196513',
					bandsEnabled: deviationBandsEnabled,
					tpoEnabled: tpoEnabled,
					volumeProfileEnabled: volumeProfileEnabled,
					monteCarloEnabled: monteCarloEnabled,
					probabilityConeEnabled: probabilityConeEnabled,
					stochasticDashboardEnabled: stochasticDashboardEnabled,
					defaultVisibleBars: 200
				});
				
				// Set up callbacks for stochastic features
				chartInstance.onModelChange = (model) => {
					debugLog('[Chart] Model changed to:', model);
					if (socket && socket.readyState === WebSocket.OPEN) {
						socket.send(JSON.stringify({ 
							type: 'change_stochastic_model', 
							model: model 
						}));
					}
				};
				
				chartInstance.onStrikeChange = (strike) => {
					debugLog('[Chart] Strike changed to:', strike);
					if (socket && socket.readyState === WebSocket.OPEN) {
						socket.send(JSON.stringify({ 
							type: 'change_strike', 
							strike: strike 
						}));
					}
				};
				
				overlayInstance = new OverlayCanvasV2(overlayCanvas, chartInstance);
				
				// Initialize with disabled states for better performance
				overlayInstance.setCrosshairEnabled(crosshairEnabled); // false by default
				
				// Initial render - force immediate render to show empty chart structure
				chartInstance.forceRender();
				
				// Force another render after a tiny delay to ensure all components are ready
				setTimeout(() => {
					chartInstance.forceRender();
				}, 50);
				
				// Force resize after DOM settles
				setTimeout(() => {
					chartInstance.resize(width, height);
				}, 10);
				
				// Force another resize after a longer delay
				setTimeout(() => {
					const rect = chartContainer.getBoundingClientRect();
					const w = Math.floor(rect.width);
					const h = Math.floor(rect.height);
					chartInstance.resize(w, h);
				}, 100);
				
				// And one more for good measure, matching typical browser rendering time
				setTimeout(() => {
					window.dispatchEvent(new Event('resize'));
				}, 250);
				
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
		
		// Clear any pending indicator updates
		if (indicatorBatchTimer) {
			clearTimeout(indicatorBatchTimer);
			indicatorBatchTimer = null;
		}
		pendingIndicatorUpdates.clear();
		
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
			selectedTimeframe={currentTimeframe}
			onCrosshairToggle={(enabled) => {
				if (overlayInstance) {
					overlayInstance.setCrosshairEnabled(enabled);
				}
			}}
			bind:deviationBandsEnabled
			onDeviationBandsToggle={(enabled) => {
				if (chartInstance) {
					chartInstance.setBandsEnabled(enabled);
				}
			}}
			bind:tpoEnabled
			onTPOToggle={(enabled) => {
				debugLog('[Chart] TPO toggle:', enabled);
				if (chartInstance) {
					chartInstance.setTPOEnabled(enabled);
					// Request TPO data from backend if enabling
					if (enabled && socket && socket.readyState === WebSocket.OPEN) {
						socket.send(JSON.stringify({ type: 'request_tpo' }));
					}
				}
			}}
			bind:volumeProfileEnabled
			onVolumeProfileToggle={(enabled) => {
				debugLog('[Chart] Volume Profile toggle:', enabled);
				if (chartInstance) {
					chartInstance.setVolumeProfileEnabled(enabled);
					// Request Volume Profile data from backend if enabling
					if (enabled && socket && socket.readyState === WebSocket.OPEN) {
						socket.send(JSON.stringify({ type: 'request_volume_profile' }));
					}
				}
			}}
			bind:monteCarloEnabled
			onMonteCarloToggle={(enabled) => {
				debugLog('[Chart] Monte Carlo toggle:', enabled);
				if (chartInstance) {
					chartInstance.setMonteCarloEnabled(enabled);
					// Request stochastic data from backend if enabling
					if (enabled && socket && socket.readyState === WebSocket.OPEN) {
						socket.send(JSON.stringify({ type: 'request_stochastic', model: 'gbm' }));
					}
				}
			}}
			bind:probabilityConeEnabled
			onProbabilityConeToggle={(enabled) => {
				debugLog('[Chart] Probability Cone toggle:', enabled);
				if (chartInstance) {
					chartInstance.setProbabilityConeEnabled(enabled);
					// Request probability data from backend if enabling
					if (enabled && socket && socket.readyState === WebSocket.OPEN) {
						socket.send(JSON.stringify({ type: 'request_probability_cone' }));
					}
				}
			}}
			bind:stochasticDashboardEnabled
			onStochasticDashboardToggle={(enabled) => {
				debugLog('[Chart] Stochastic Dashboard toggle:', enabled);
				if (chartInstance) {
					chartInstance.setStochasticDashboardEnabled(enabled);
					// Request stochastic parameters from backend if enabling
					if (enabled && socket && socket.readyState === WebSocket.OPEN) {
						socket.send(JSON.stringify({ type: 'request_stochastic_params' }));
					}
				}
			}}
			onTimeframeChange={handleTimeframeChange}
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
	
	/* TPO and Volume Profile canvases */
	:global(.tpo-canvas) {
		position: absolute;
		top: 0;
		right: 0;
		z-index: 3;
		pointer-events: none;
		border-left: 1px solid #1a1a1a;
		background: rgba(10, 10, 10, 0.95);
		box-shadow: -2px 0 8px rgba(0, 0, 0, 0.5);
	}
	
	:global(.volume-profile-canvas) {
		position: absolute;
		top: 0;
		left: 0;
		z-index: 3;
		pointer-events: none;
		border-right: 1px solid #1a1a1a;
		background: rgba(10, 10, 10, 0.95);
		box-shadow: 2px 0 8px rgba(0, 0, 0, 0.5);
	}
	
	
	:global(.stochastic-dashboard-canvas) {
		position: absolute;
		bottom: 10px;
		left: 10px;
		z-index: 4;
		pointer-events: auto;
		border: 1px solid #1a1a1a;
		background: rgba(10, 10, 10, 0.95);
		backdrop-filter: blur(10px);
		-webkit-backdrop-filter: blur(10px);
		box-shadow: 0 4px 16px rgba(0, 0, 0, 0.5);
		border-radius: 8px;
	}
</style>
