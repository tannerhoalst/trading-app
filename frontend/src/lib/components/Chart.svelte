<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartRendererV2 } from '$lib/trading-charts/ChartRendererV2.js';
	import { OverlayCanvasV2 } from '$lib/trading-charts/OverlayCanvasV2.js';
	import ChartHeader from './ChartHeader.svelte';
	import { getWebSocketUrl } from '$lib/config.js';
	import {
		aggregateCandles,
		DEFAULT_TIMEFRAME,
		getDefaultVisibleBars
	} from '$lib/utils/timeframeAggregator.js';
	import { toEpochMilliseconds } from '$lib/utils/timestamp.js';
	import {
		MarketDataClient,
		createMetricState,
		hasTradeMetrics,
		historicalRowToBar,
		isMetricAvailable,
		reduceMetricState,
		volumeProfileMessageToState
	} from '$lib/protocol/marketDataClient.js';

	let chartCanvas;
	let overlayCanvas;
	let chartInstance;
	let overlayInstance;
	let marketDataClient;
	let connectionStatus = 'disconnected';
	let dataLoadingProgress = { loaded: 0, total: 0, isLoading: false };
	let chartContainer;
	let isInitialized = false;
	let crosshairEnabled = true;
	let deviationBandsEnabled = true;
	let volumeProfileEnabled = true;
	let usSessionRangeEnabled = true;
	let latestVolumeProfile = null;
	let currentTimeframe = DEFAULT_TIMEFRAME;
	let minuteData = []; // Store all 1-minute candle data
	let maintenanceEvent = null; // Track backend maintenance windows
	let maintenanceTimer;
	const lifecycleTimers = new Set();
	let metricState = createMetricState();

	// Track reconnection attempts
	let reconnectAttempts = 0;
	const maxReconnectAttempts = Number.POSITIVE_INFINITY;
	const reconnectDelay = 2000;

	function applyMetricMessage(payload) {
		metricState = reduceMetricState(metricState, payload);
	}

	// Track the current candle time to know when to create new vs update
	const debugLog = (...args) => {
		if (import.meta.env.DEV && import.meta.env.VITE_CHART_DEBUG === 'true') {
			console.debug(...args);
		}
	};

	function scheduleLifecycleTask(callback, delayMs) {
		const timer = setTimeout(() => {
			lifecycleTimers.delete(timer);
			if (isInitialized) callback();
		}, delayMs);
		lifecycleTimers.add(timer);
		return timer;
	}

	function clearLifecycleTasks() {
		for (const timer of lifecycleTimers) clearTimeout(timer);
		lifecycleTimers.clear();
	}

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
		premium: { window_minutes: 7200, minimum_samples: 20 }
	};

	// Store raw values for all indicators - we'll calculate relatives on-demand for visible data only
	// This improves performance by avoiding recalculation of thousands of points
	let rawIndicatorData = {
		tapeSpeed: new Map(), // time -> raw_value
		openInterest: new Map(), // time -> raw_value
		perpImbalance: new Map(), // time -> {raw_value, perp_delta, spot_delta}
		premium: new Map() // time -> raw_value
	};
	const maxDataPoints = 10080; // Match the chart's max data points (1 week of minute data)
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

	function recordHistoricalMetrics(row, openMs) {
		if (!hasTradeMetrics(row)) return;
		if (isMetricAvailable(row, 'tape_speed')) {
			rawIndicatorData.tapeSpeed.set(openMs, row.tape.number_of_trades);
		}
		if (isMetricAvailable(row, 'open_interest') && row.imbalance.open_interest > 0) {
			rawIndicatorData.openInterest.set(openMs, row.imbalance.open_interest);
		}
		if (isMetricAvailable(row, 'perp_imbalance')) {
			rawIndicatorData.perpImbalance.set(openMs, {
				raw_value: row.imbalance.perp_imbalance,
				perp_delta: row.imbalance.perp_volume_delta ?? row.imbalance.perp_delta ?? 0,
				spot_delta: row.imbalance.spot_volume_delta ?? row.imbalance.spot_delta ?? 0
			});
		}
		if (isMetricAvailable(row, 'premium') && Number.isFinite(row.premium?.basis_bps)) {
			rawIndicatorData.premium.set(openMs, row.premium.basis_bps);
		}
	}

	// Function to fill gaps in historical data
	function fillHistoricalGaps(data) {
		if (!data || data.length < 2) return data;
		const normalized = data.map((item) => ({
			...item,
			candle_open_time: toEpochMilliseconds(item.candle_open_time)
		}));

		debugLog('[fillHistoricalGaps] Input data length:', data.length);
		debugLog(
			'[fillHistoricalGaps] First candle time:',
			normalized[0].candle_open_time,
			'date:',
			new Date(normalized[0].candle_open_time).toISOString()
		);
		debugLog(
			'[fillHistoricalGaps] Last candle time:',
			normalized[normalized.length - 1].candle_open_time,
			'date:',
			new Date(normalized[normalized.length - 1].candle_open_time).toISOString()
		);

		const filled = [];
		const sorted = normalized.sort((a, b) => a.candle_open_time - b.candle_open_time);

		let lastCandle = sorted[0];
		filled.push(lastCandle);

		let totalGapsFilled = 0;
		const gapDetails = [];

		for (let i = 1; i < sorted.length; i++) {
			const currentCandle = sorted[i];
			const timeDiff = currentCandle.candle_open_time - lastCandle.candle_open_time;

			// If gap is more than 90 seconds (1.5 minutes), fill with placeholder candles
			// We use 90 seconds to account for small delays but still fill actual gaps
			if (timeDiff > 90_000) {
				const gapsToFill = Math.floor(timeDiff / 60_000) - 1;
				totalGapsFilled += gapsToFill;

				if (i < 10) {
					// Log first few gaps for debugging
					gapDetails.push({
						from: new Date(lastCandle.candle_open_time).toISOString(),
						to: new Date(currentCandle.candle_open_time).toISOString(),
						gapMinutes: timeDiff / 60_000,
						filledCount: gapsToFill
					});
				}

				for (let j = 1; j <= gapsToFill; j++) {
					const gapTime = lastCandle.candle_open_time + j * 60_000;
					// Create placeholder with previous close as OHLC
					const placeholder = {
						...lastCandle,
						price_only: true,
						provenance: {
							candle: 'unavailable',
							bands: 'unavailable',
							tape_speed: 'unavailable',
							perp_imbalance: 'unavailable',
							premium: 'unavailable',
							open_interest: 'unavailable',
							spot_pressure: 'unavailable',
							book_balance: 'unavailable',
							liquidation_delta: 'unavailable'
						},
						candle_open_time: gapTime,
						current_time: gapTime,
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

		debugLog(
			`[fillHistoricalGaps] Filled ${totalGapsFilled} gaps in historical data (${data.length} -> ${filled.length} candles)`
		);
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

	function handleSystemEvent(payload) {
		const { event, status, details, data } = payload;

		if (event === 'daily_backfill') {
			const dayLabel = data?.day ?? 'previous day';

			if (status === 'starting') {
				maintenanceEvent = {
					status: 'starting',
					message: `Reconciling ${dayLabel} trades…`
				};
				dataLoadingProgress = { loaded: 0, total: 0, isLoading: true };
				connectionStatus = 'maintenance';
			} else if (status === 'completed') {
				const inserted = data?.inserted ?? 0;
				maintenanceEvent = {
					status: 'completed',
					message: `Daily backfill complete (${inserted} trades)`
				};
				dataLoadingProgress = { ...dataLoadingProgress, isLoading: false };
				connectionStatus = 'connected';

				clearTimeout(maintenanceTimer);
				maintenanceTimer = setTimeout(() => {
					maintenanceEvent = null;
				}, 5000);
			} else if (status === 'failed') {
				maintenanceEvent = {
					status: 'failed',
					message: `Daily backfill failed: ${details ?? 'see logs for details'}`
				};
				dataLoadingProgress = { ...dataLoadingProgress, isLoading: false };
				connectionStatus = 'error';
			}
		}
	}

	// Handle timeframe change
	function handleTimeframeChange(newTimeframe) {
		debugLog(
			`[Chart] handleTimeframeChange called with:`,
			newTimeframe,
			'current:',
			currentTimeframe,
			'chartInstance:',
			!!chartInstance
		);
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
			debugLog(
				`[Timeframe] Aggregated ${minuteData.length} 1m candles to ${aggregatedData.length} ${newTimeframe} candles`
			);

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
		marketDataClient?.disconnect();
		marketDataClient = new MarketDataClient({
			url: getWebSocketUrl(),
			reconnectDelayMs: reconnectDelay,
			shouldReconnect: () => isInitialized,
			onStatus: (status, attempts) => {
				connectionStatus = status;
				reconnectAttempts = attempts;
			},
			onError: (error) => console.error('[WebSocket]', error),
			onMessage: (payload) => {
				try {
					applyMetricMessage(payload);
					// Check message type
					if (payload.type === 'protocol') {
						return;
					} else if (payload.type === 'historical') {
						// Clear raw data arrays for fresh historical load
						// Clear all raw data maps
						rawIndicatorData.tapeSpeed.clear();
						rawIndicatorData.openInterest.clear();
						rawIndicatorData.perpImbalance.clear();
						rawIndicatorData.premium.clear();

						// Clear minute data store
						minuteData = [];

						// First, calculate min/max ranges from historical data
						const metricRows = payload.data.filter(hasTradeMetrics);
						if (metricRows.length > 0) {
							let tsMin = Infinity,
								tsMax = -Infinity;
							let oiMin = Infinity,
								oiMax = -Infinity;
							let imbMax = 0;

							for (const t of metricRows) {
								// Tape speed
								if (isMetricAvailable(t, 'tape_speed')) {
									const ts = t.tape.number_of_trades;
									if (ts < tsMin) tsMin = ts;
									if (ts > tsMax) tsMax = ts;
								}

								// Open interest
								if (isMetricAvailable(t, 'open_interest')) {
									const oi = t.imbalance.open_interest;
									if (oi < oiMin) oiMin = oi;
									if (oi > oiMax) oiMax = oi;
								}

								// Perp imbalance (absolute max)
								if (isMetricAvailable(t, 'perp_imbalance')) {
									const imb = Math.abs(t.imbalance.perp_imbalance);
									if (imb > imbMax) imbMax = imb;
								}
							}

							// Update ranges for local calculation
							relativeRanges = {
								tape_speed: {
									min: Number.isFinite(tsMin) ? tsMin : 0,
									max: Number.isFinite(tsMax) ? tsMax : 0
								},
								open_interest: {
									min: Number.isFinite(oiMin) ? oiMin : 0,
									max: Number.isFinite(oiMax) ? oiMax : 0
								},
								perp_imbalance: { max: imbMax },
								premium: relativeRanges.premium
							};
							chartInstance?.setRelativeRanges(relativeRanges);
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
								const openMs = toEpochMilliseconds(historicalData.candle_open_time);

								if (idx < 5) {
									// Log first few conversions
									debugLog(
										'[Chart] Bar',
										idx,
										'- time (seconds):',
										historicalData.candle_open_time,
										'-> time (ms):',
										openMs,
										'-> date:',
										new Date(openMs).toISOString()
									);
								}

								recordHistoricalMetrics(historicalData, openMs);
								return historicalRowToBar({
									...historicalData,
									candle_open_time: openMs
								});
							});

							// Store 1-minute data
							minuteData.push(...bars);
							trimMinuteDataIfNeeded();

							// Aggregate to current timeframe if not 1m
							const dataToAdd =
								currentTimeframe === '1m' ? bars : aggregateCandles(bars, currentTimeframe);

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
									const chunkBars = chunk.map((historicalData) => {
										const openMs = toEpochMilliseconds(historicalData.candle_open_time);

										recordHistoricalMetrics(historicalData, openMs);
										return historicalRowToBar({
											...historicalData,
											candle_open_time: openMs
										});
									});

									// Store 1-minute data
									minuteData.push(...chunkBars);
									trimMinuteDataIfNeeded();

									// Aggregate to current timeframe if not 1m
									const dataToAdd =
										currentTimeframe === '1m'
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
					} else if (payload.type === 'volume_profile') {
						latestVolumeProfile = volumeProfileMessageToState(payload);
						chartInstance?.setVolumeProfile(latestVolumeProfile);
					} else if (payload.type === 'system') {
						handleSystemEvent(payload);
					} else if (payload.type === 'relative_ranges') {
						relativeRanges = payload.ranges;
						chartInstance?.setRelativeRanges(relativeRanges);
					} else if (payload.type === 'candle') {
						// Handle real-time candle updates
						const openMs = toEpochMilliseconds(payload.time);

						// Store raw tape speed value for relative calculations
						const rawTapeSpeed = payload.tape_speed;
						rawIndicatorData.tapeSpeed.set(openMs, rawTapeSpeed);

						// Update chart with new candle data
						if (chartInstance) {
							const existingMinute = minuteData.find((c) => c.time === openMs);
							const previousMinute = minuteData[minuteData.length - 1];
							const candleData = {
								time: openMs,
								open: payload.open,
								high: payload.high,
								low: payload.low,
								close: payload.close,
								volume: payload.volume,
								tapeSpeed: rawTapeSpeed,
								openInterest:
									existingMinute?.openInterest ??
									rawIndicatorData.openInterest.get(openMs) ??
									previousMinute?.openInterest ??
									null,
								perpImbalance: existingMinute?.perpImbalance ?? null,
								relativePerpImbalance: existingMinute?.relativePerpImbalance ?? null,
								buyLiquidations:
									existingMinute?.buyLiquidations ?? previousMinute?.buyLiquidations ?? null,
								sellLiquidations:
									existingMinute?.sellLiquidations ?? previousMinute?.sellLiquidations ?? null,
								buyLiquidationEvent: existingMinute?.buyLiquidationEvent ?? null,
								sellLiquidationEvent: existingMinute?.sellLiquidationEvent ?? null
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
								const existingIndex = minuteData.findIndex((c) => c.time === openMs);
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

						// Normalize the mixed legacy timestamp units at the protocol boundary.
						const openMs = toEpochMilliseconds(payload.time);
						const rawOI = payload.value;

						// Store raw value for relative calculations
						rawIndicatorData.openInterest.set(openMs, rawOI);

						// Update minute data store
						const minuteIndex = minuteData.findIndex((c) => c.time === openMs);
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
						// Handle synchronized Binance-perpetual/Bitstamp-spot USD-premium updates.
						// Normalize the mixed legacy timestamp units at the protocol boundary.
						const openMs = toEpochMilliseconds(payload.time);
						const rawPremium = Number(payload.basis_bps);
						if (!Number.isFinite(rawPremium)) return;

						// Store raw value for relative calculations
						rawIndicatorData.premium.set(openMs, rawPremium);

						// Update minute data store
						const minuteIndex = minuteData.findIndex((c) => c.time === openMs);
						if (minuteIndex >= 0) {
							minuteData[minuteIndex].premium = rawPremium;
							minuteData[minuteIndex].premiumScore = payload.normalized_score;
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
									batchIndicatorUpdate(latestAgg.time, 'premiumScore', latestAgg.premiumScore);
								}
							} else {
								// Batch update with signed basis points.
								batchIndicatorUpdate(openMs, 'premium', rawPremium);
								batchIndicatorUpdate(openMs, 'premiumScore', payload.normalized_score);
							}
						}
					} else if (payload.type === 'liquidation_delta') {
						// Forced-order timestamps are event times; attach cumulative totals to their minute.
						const eventMs = toEpochMilliseconds(payload.time);
						const openMs = Math.floor(eventMs / 60_000) * 60_000;
						const minuteIndex = minuteData.findIndex((c) => c.time === openMs);
						if (minuteIndex < 0) return;

						const buyLiquidations = Number(payload.buy_liquidations);
						const sellLiquidations = Number(payload.sell_liquidations);
						const lastDelta = Number(payload.last_delta);
						if (
							!Number.isFinite(buyLiquidations) ||
							!Number.isFinite(sellLiquidations) ||
							!Number.isFinite(lastDelta)
						)
							return;
						minuteData[minuteIndex].buyLiquidations = buyLiquidations;
						minuteData[minuteIndex].sellLiquidations = sellLiquidations;
						if (lastDelta > 0) {
							minuteData[minuteIndex].buyLiquidationEvent =
								(minuteData[minuteIndex].buyLiquidationEvent ?? 0) + lastDelta;
						} else if (lastDelta < 0) {
							minuteData[minuteIndex].sellLiquidationEvent =
								(minuteData[minuteIndex].sellLiquidationEvent ?? 0) + Math.abs(lastDelta);
						}

						if (chartInstance) {
							if (currentTimeframe === '1m') {
								batchIndicatorUpdate(openMs, 'buyLiquidations', buyLiquidations);
								batchIndicatorUpdate(openMs, 'sellLiquidations', sellLiquidations);
								batchIndicatorUpdate(
									openMs,
									'buyLiquidationEvent',
									minuteData[minuteIndex].buyLiquidationEvent ?? null
								);
								batchIndicatorUpdate(
									openMs,
									'sellLiquidationEvent',
									minuteData[minuteIndex].sellLiquidationEvent ?? null
								);
							} else {
								const recentAggregated = aggregateCandles(minuteData.slice(-60), currentTimeframe);
								const latestAgg = recentAggregated[recentAggregated.length - 1];
								if (latestAgg) {
									batchIndicatorUpdate(
										latestAgg.time,
										'buyLiquidations',
										latestAgg.buyLiquidations
									);
									batchIndicatorUpdate(
										latestAgg.time,
										'sellLiquidations',
										latestAgg.sellLiquidations
									);
									batchIndicatorUpdate(
										latestAgg.time,
										'buyLiquidationEvent',
										latestAgg.buyLiquidationEvent
									);
									batchIndicatorUpdate(
										latestAgg.time,
										'sellLiquidationEvent',
										latestAgg.sellLiquidationEvent
									);
								}
							}
						}
					} else if (payload.type === 'imbalance') {
						// Handle perp imbalance updates
						// Normalize the mixed legacy timestamp units at the protocol boundary.
						const openMs = toEpochMilliseconds(payload.time);
						const rawImbalance = payload.value;

						// Store raw value for relative calculations
						rawIndicatorData.perpImbalance.set(openMs, {
							raw_value: rawImbalance,
							perp_delta: payload.perp_delta ?? payload.perp_volume_delta ?? 0,
							spot_delta: payload.spot_delta ?? payload.spot_volume_delta ?? 0
						});

						// Schema v7 sends continuous reversal confidence separately from the raw fast state.
						const transmittedScore = Number(payload.normalized_score);
						const relativeImbalance = Number.isFinite(transmittedScore)
							? Math.max(-1, Math.min(1, transmittedScore))
							: 0;

						// Update minute data store with both raw and relative values
						const minuteIndex = minuteData.findIndex((c) => c.time === openMs);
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
									batchIndicatorUpdate(
										latestAgg.time,
										'relativePerpImbalance',
										latestAgg.relativePerpImbalance
									);
								}
							} else {
								// Keep the raw and render scores synchronized on the live bar.
								batchIndicatorUpdate(openMs, 'perpImbalance', rawImbalance);
								batchIndicatorUpdate(openMs, 'relativePerpImbalance', relativeImbalance);
							}
						}
					} else if (payload.type === 'tape_speed') {
						// Handle tape speed updates (sent with every perp trade)

						// Normalize the mixed legacy timestamp units at the protocol boundary.
						const openMs = toEpochMilliseconds(payload.time);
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
						// Normalize the mixed legacy timestamp units at the protocol boundary.
						const openMs = toEpochMilliseconds(payload.time);

						if (chartInstance) {
							// Validate time against current candle
							if (currentCandleTimeMs && openMs > currentCandleTimeMs) {
								return;
							}

							// Batch update all bands values at once
							batchIndicatorUpdate(openMs, 'vwap', payload.vwap);
							batchIndicatorUpdate(openMs, 'bandStd', payload.std);
							batchIndicatorUpdate(openMs, 'upperBand', payload.outer_upper);
							batchIndicatorUpdate(openMs, 'lowerBand', payload.outer_lower);
							batchIndicatorUpdate(openMs, 'innerUpperBand', payload.inner_upper);
							batchIndicatorUpdate(openMs, 'innerLowerBand', payload.inner_lower);
						}
					}
				} catch (error) {
					console.error('Error processing WebSocket data:', error);
				}
			}
		});
		marketDataClient.connect();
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
	let onResize;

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

		// Add a small delay to ensure DOM is fully rendered
		scheduleLifecycleTask(() => {
			handleResize();

			// Get the actual dimensions after resize
			const rect = chartContainer.getBoundingClientRect();
			const width = Math.floor(rect.width);
			const height = Math.floor(rect.height);

			try {
				debugLog('[Chart] Creating ChartRendererV2 with dimensions:', width, 'x', height);
				// Keep price action emotionally neutral; the session strip still identifies market hours.
				chartInstance = new ChartRendererV2(chartCanvas, {
					width: width,
					height: height,
					candleStyle: 'candles', // Options: 'candles', 'hollow', 'bars', 'line'
					currentPriceColor: '#1e3a8a',
					currentPriceTextColor: '#ffffff',
					tapeSpeedValueColor: '#334155',
					perpImbalanceValueColor: '#3730a3',
					leverageExhaustionValueColor: '#1e3a8a',
					rightMargin: 80, // Increased for better label visibility
					tapeSpeedColor: '#b59a68',
					tapeSpeedWidth: 1.25,
					imbalanceLineColor: '#FFFFFF',
					imbalanceLineWidth: 1,
					bandsEnabled: deviationBandsEnabled,
					volumeProfileEnabled,
					usSessionRangeEnabled,
					defaultVisibleBars: 200
				});
				chartInstance.setRelativeRanges(relativeRanges);
				if (latestVolumeProfile) chartInstance.setVolumeProfile(latestVolumeProfile);

				overlayInstance = new OverlayCanvasV2(overlayCanvas, chartInstance);

				overlayInstance.setCrosshairEnabled(crosshairEnabled);

				// Initial render - force immediate render to show empty chart structure
				chartInstance.forceRender();

				// Force another render after a tiny delay to ensure all components are ready
				scheduleLifecycleTask(() => {
					chartInstance.forceRender();
				}, 50);

				// Force resize after DOM settles
				scheduleLifecycleTask(() => {
					chartInstance.resize(width, height);
				}, 10);

				// Force another resize after a longer delay
				scheduleLifecycleTask(() => {
					const rect = chartContainer.getBoundingClientRect();
					const w = Math.floor(rect.width);
					const h = Math.floor(rect.height);
					chartInstance.resize(w, h);
				}, 100);

				// And one more for good measure, matching typical browser rendering time
				scheduleLifecycleTask(() => {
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

		// Cleanup function
		return () => {
			clearLifecycleTasks();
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
		clearTimeout(maintenanceTimer);
		clearLifecycleTasks();

		// Cleanup WebSocket
		marketDataClient?.disconnect();
		marketDataClient = null;

		// Cleanup overlay instance
		if (overlayInstance?.destroy) {
			overlayInstance.destroy();
			overlayInstance = null;
		}

		// Cleanup chart instance
		if (chartInstance?.dispose) {
			chartInstance.dispose();
			chartInstance = null;
		}

		// Remove event listeners
		if (onResize) window.removeEventListener('resize', onResize);
	});
</script>

<div class="chart-container">
	{#if maintenanceEvent}
		<div class="maintenance-banner" data-status={maintenanceEvent.status}>
			<span>{maintenanceEvent.message}</span>
		</div>
	{/if}
	<header class="header-region">
		<ChartHeader
			{connectionStatus}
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
			bind:volumeProfileEnabled
			onVolumeProfileToggle={(enabled) => {
				chartInstance?.setVolumeProfileEnabled(enabled);
			}}
			bind:usSessionRangeEnabled
			onUsSessionRangeToggle={(enabled) => {
				chartInstance?.setUsSessionRangeEnabled(enabled);
			}}
			onTimeframeChange={handleTimeframeChange}
		/>
	</header>
	<div class="chart-area" bind:this={chartContainer}>
		<canvas bind:this={chartCanvas} class="chart-canvas"></canvas>
		<canvas bind:this={overlayCanvas} class="overlay-canvas"></canvas>
		{#if dataLoadingProgress.isLoading}
			<div class="loading-indicator">
				{#if dataLoadingProgress.total > 0}
					Loading historical data: {Math.round(
						(dataLoadingProgress.loaded / dataLoadingProgress.total) * 100
					)}%
				{:else}
					Loading historical data…
				{/if}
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

	.header-region {
		position: relative;
		z-index: 10;
		flex: 0 0 auto;
		background: #0a0a0a;
		border-bottom: 1px solid #1a1a1a;
	}

	.maintenance-banner {
		position: relative;
		z-index: 15;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 0.35rem 0.75rem;
		font-size: 0.75rem;
		line-height: 1.1;
		color: #dbeafe;
		background: rgba(37, 99, 235, 0.18);
		border-bottom: 1px solid rgba(96, 165, 250, 0.25);
		backdrop-filter: blur(6px);
	}

	.maintenance-banner[data-status='failed'] {
		color: #fee2e2;
		background: rgba(220, 38, 38, 0.18);
		border-color: rgba(248, 113, 113, 0.3);
	}

	.maintenance-banner[data-status='completed'] {
		color: #dcfce7;
		background: rgba(34, 197, 94, 0.18);
		border-color: rgba(134, 239, 172, 0.3);
	}

	.chart-area {
		position: relative;
		flex: 1;
		width: 100%;
		overflow: hidden;
		background: #000;
	}

	.chart-canvas,
	.overlay-canvas {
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
