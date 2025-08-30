<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartCanvasV2 } from '$lib/trading-charts/ChartCanvasV2.js';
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
		
		const { max } = relativeRanges.perp_imbalance;
		const value = (max === 0) ? 0 : Math.max(-1, Math.min(1, raw / max));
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
	
	// Clear cache when ranges change
	function invalidateRelativeCache() {
		relativeCache.tapeSpeed.clear();
		relativeCache.openInterest.clear();
		relativeCache.perpImbalance.clear();
		relativeCache.premium.clear();
	}
	
	// Update only visible indicators when ranges change
	function updateVisibleIndicators(startTime, endTime) {
		if (!chartInstance) return;
		
		console.log('[Performance] Updating only visible indicators');
		
		// Calculate relative values only for visible tape speed data
		const visibleTapeSpeed = [];
		for (const [time, raw] of rawIndicatorData.tapeSpeed) {
			if (time >= startTime && time <= endTime) {
				visibleTapeSpeed.push({
					time,
					raw: calculateRelativeTapeSpeed(time, raw)
				});
			}
		}
		if (visibleTapeSpeed.length > 0) {
			chartInstance.updateVisibleTapeSpeed(visibleTapeSpeed);
		}
		
		// Calculate relative values for visible perp imbalance/OI data
		const visiblePerpImbalance = [];
		for (const [time, imbData] of rawIndicatorData.perpImbalance) {
			if (time >= startTime && time <= endTime) {
				const point = {
					time,
					imb: calculateRelativeImbalance(time, imbData.raw_value),
					perp_delta: imbData.perp_delta,
					spot_delta: imbData.spot_delta
				};
				
				// Add OI if we have it for this time
				if (rawIndicatorData.openInterest.has(time)) {
					point.oi = calculateRelativeOI(time, rawIndicatorData.openInterest.get(time));
					point.oi_actual = rawIndicatorData.openInterest.get(time);
				}
				
				visiblePerpImbalance.push(point);
			}
		}
		if (visiblePerpImbalance.length > 0) {
			chartInstance.updateVisiblePerpImbalance(visiblePerpImbalance);
		}
		
		// Calculate relative values for visible premium data
		const visiblePremium = [];
		for (const [time, raw] of rawIndicatorData.premium) {
			if (time >= startTime && time <= endTime) {
				visiblePremium.push({
					time,
					raw: calculateRelativePremium(time, raw),
					premium_actual: raw
				});
			}
		}
		if (visiblePremium.length > 0) {
			chartInstance.updateVisiblePremium(visiblePremium);
		}
		
		// Schedule render for updated indicators
		scheduleRender(['tapeSpeed', 'perpImbalance', 'premium']);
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
					// Clear all raw data maps
					rawIndicatorData.tapeSpeed.clear();
					rawIndicatorData.openInterest.clear();
					rawIndicatorData.perpImbalance.clear();
					rawIndicatorData.premium.clear();
					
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
					
					// Load historical data using the new unified model
					if (chartInstance) {
						chartInstance.setHistoricalData(initialData);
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
							
							// Load additional historical data
							if (chartInstance) {
								// Append to existing data
								for (const historicalData of chunk) {
									const openMs = historicalData.candle_open_time * 1000;
									chartInstance.dataSeries.addBar({
										...historicalData,
										time: openMs
									});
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
					// Update ranges and invalidate cache for smooth recalculation
					console.log('[Relative Ranges] Updated ranges, invalidating cache');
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
							rawIndicatorData.tapeSpeed.set(openMs, rawTapeSpeed);
							trimRawDataIfNeeded();
							
							chartInstance.newCandle(candlePoint);
							chartInstance.newTapeSpeed(tapePoint);
						} else {
							// Update existing candle - update the raw value
							rawIndicatorData.tapeSpeed.set(openMs, rawTapeSpeed);
							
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
					
					// Debug: Check what OI values we're getting
					const relativeOI = calculateRelativeOI(openMs, rawOI);
					console.log('[OI] Raw:', rawOI, 'Relative:', relativeOI, 'Time:', payload.time, 'vs current candle:', currentCandleTime);
					
					if (chartInstance) {
						const perpPoint = {
							time: openMs,
							oi: calculateRelativeOI(openMs, rawOI),
							oi_actual: rawOI
						};
						
						if (currentCandleTime !== payload.time) {
							// OI update for a different candle - only process if it's not a future candle
							// (i.e., only if we've already seen a candle update for this time)
							if (currentCandleTime && payload.time > currentCandleTime) {
								// This is a future candle - ignore the OI update until we get the candle
								console.log('[OI] Ignoring future OI update:', payload.time, '> current:', currentCandleTime);
								return;
							}
							// This is likely an old/historical candle - update it
							rawIndicatorData.openInterest.set(openMs, rawOI);
							trimRawDataIfNeeded();
							chartInstance.updatePerpImbalance(perpPoint);
						} else if (!currentCandleHasOI) {
							// First OI for this candle
							currentCandleHasOI = true;
							rawIndicatorData.openInterest.set(openMs, rawOI);
							trimRawDataIfNeeded();
							chartInstance.newPerpImbalance(perpPoint);
						} else {
							// Update existing OI for this candle
							rawIndicatorData.openInterest.set(openMs, rawOI);
							chartInstance.updatePerpImbalance(perpPoint);
						}
						// Only render perp imbalance panel
						scheduleRender(['perpImbalance']);
					}
				} else if (payload.type === 'premium') {
					// Handle premium updates
					const openMs = payload.time * 1000;
					const rawPremium = payload.value;
					
					// Debug: Check what premium values we're getting
					const relativePrem = calculateRelativePremium(openMs, rawPremium);
					console.log('[Premium] Raw:', rawPremium, 'Relative:', relativePrem, 'Ranges:', relativeRanges.premium);
					
					if (chartInstance) {
						const premPoint = {
							time: openMs,
							raw: relativePrem,
							premium_actual: rawPremium
						};
						
						if (currentCandleTime !== payload.time) {
							// New candle - add new point
							currentCandleHasPremium = true;
							rawIndicatorData.premium.set(openMs, rawPremium);
							trimRawDataIfNeeded();
							chartInstance.newPremium(premPoint);
						} else if (!currentCandleHasPremium) {
							// First premium for this candle
							currentCandleHasPremium = true;
							rawIndicatorData.premium.set(openMs, rawPremium);
							trimRawDataIfNeeded();
							chartInstance.newPremium(premPoint);
						} else {
							// Update existing premium for this candle
							rawIndicatorData.premium.set(openMs, rawPremium);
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
							rawIndicatorData.perpImbalance.set(openMs, {
								raw_value: rawImbalance,
								perp_delta: payload.perp_delta,
								spot_delta: payload.spot_delta
							});
							trimRawDataIfNeeded();
							chartInstance.newPerpImbalance(imbPoint);
						} else if (!currentCandleHasImbalance) {
							// First imbalance for this candle
							currentCandleHasImbalance = true;
							rawIndicatorData.perpImbalance.set(openMs, {
								raw_value: rawImbalance,
								perp_delta: payload.perp_delta,
								spot_delta: payload.spot_delta
							});
							trimRawDataIfNeeded();
							chartInstance.newPerpImbalance(imbPoint);
						} else {
							// Update existing imbalance for this candle
							const imbData = rawIndicatorData.perpImbalance.get(openMs) || {};
							imbData.raw_value = rawImbalance;
							imbData.perp_delta = payload.perp_delta;
							imbData.spot_delta = payload.spot_delta;
							rawIndicatorData.perpImbalance.set(openMs, imbData);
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
			// Store raw values in Maps for efficient lookup
			rawIndicatorData.tapeSpeed.set(openMs, t.tape.number_of_trades);
			rawIndicatorData.openInterest.set(openMs, t.imbalance.open_interest);
			rawIndicatorData.perpImbalance.set(openMs, {
				raw_value: t.imbalance.perp_imbalance,
				perp_delta: t.imbalance.perp_delta || 0,
				spot_delta: t.imbalance.spot_delta || 0
			});
			rawIndicatorData.premium.set(openMs, t.premium.premium);
			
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
				raw: calculateRelativeTapeSpeed(openMs, t.tape.number_of_trades)
			};

			const perpPoint = {
				time: openMs,
				imb: calculateRelativeImbalance(openMs, t.imbalance.perp_imbalance),
				oi: calculateRelativeOI(openMs, t.imbalance.open_interest),
				oi_actual: t.imbalance.open_interest // actual value for y-axis labels
			};

			const premPoint = {
				time: openMs,
				raw: calculateRelativePremium(openMs, t.premium.premium),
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
			
			// Get the actual dimensions after resize
			const rect = chartContainer.getBoundingClientRect();
			const width = Math.floor(rect.width);
			const height = Math.floor(rect.height);
			
			try {
				// Create chart with TradingView-like unified data model
				chartInstance = new ChartCanvasV2(chartCanvas, {
					initialWidth: width,
					initialHeight: height,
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
					data: []
				});
				
				overlayInstance = new OverlayCanvas(overlayCanvas, chartInstance);
				
				// Initialize with disabled states for better performance
				overlayInstance.setEnabled(crosshairEnabled); // false by default
				chartInstance.setBandsEnabled(deviationBandsEnabled); // false by default
				
				// Force a proper resize after chart creation to ensure transforms are set
				chartInstance.handleResize(width, height);
				
				// Force an initial render to make sure everything is initialized
				chartInstance.render();
				
				// CRITICAL: Force multiple resizes to ensure all canvases are properly sized
				// This mimics what happens when dev tools open
				setTimeout(() => {
					chartInstance.handleResize(width, height);
					chartInstance.render();
				}, 10);
				
				// Force another resize after a longer delay
				setTimeout(() => {
					const rect = chartContainer.getBoundingClientRect();
					const w = Math.floor(rect.width);
					const h = Math.floor(rect.height);
					chartInstance.handleResize(w, h);
					chartInstance.render();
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