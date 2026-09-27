<script>
	import { onMount, onDestroy } from 'svelte';
	import { ChartRendererV2 } from '$lib/trading-charts/ChartRendererV2.js';
	import { OverlayCanvasV2 } from '$lib/trading-charts/OverlayCanvasV2.js';
	import ChartHeader from './ChartHeader.svelte';
	import { getWebSocketUrl } from '$lib/config.js';
	import {
		aggregateCandles,
		DEFAULT_TIMEFRAME,
		getDefaultVisibleBars,
		getIntervalStart
	} from '$lib/utils/timeframeAggregator.js';
	import { toEpochMilliseconds } from '$lib/utils/timestamp.js';
	import { DEFAULT_CANDLE_COLOR_MODE } from '$lib/utils/candleColors.js';
	import { validatedPremiumBasisPoints } from '$lib/utils/premium.js';
	import {
		MarketDataClient,
		derivativeMetricsToBar,
		historicalRowToBar,
		mergeHistoricalAndLiveBars,
		openInterestProfileMessageToState
	} from '$lib/protocol/marketDataClient.js';

	let chartCanvas;
	let overlayCanvas;
	let chartContainer;
	let chartInstance;
	let overlayInstance;
	let marketDataClient;
	let isInitialized = false;
	let connectionStatus = 'disconnected';
	let reconnectAttempts = 0;
	const maxReconnectAttempts = Number.POSITIVE_INFINITY;
	let dataLoadingProgress = { loaded: 0, total: 0, isLoading: false };
	let maintenanceEvent = null;
	let maintenanceTimer;
	let currentTimeframe = DEFAULT_TIMEFRAME;
	let candleColorMode = DEFAULT_CANDLE_COLOR_MODE;
	let crosshairEnabled = false;
	let deviationBandsEnabled = false;
	let openInterestProfileEnabled = false;
	let usSessionRangeEnabled = false;
	let lastPriceEnabled = false;
	let latestOpenInterestProfile = null;
	let minuteData = [];
	const pendingIndicators = new Map();
	const maxDataPoints = 10080;
	let onResize;

	function chartData() {
		return currentTimeframe === '1m' ? minuteData : aggregateCandles(minuteData, currentTimeframe);
	}

	function reloadChart() {
		if (!chartInstance) return;
		chartInstance.addData(chartData());
	}

	function trimMinuteData() {
		if (minuteData.length > maxDataPoints) minuteData.splice(0, minuteData.length - maxDataPoints);
	}

	function updateIndicators(openMs, values) {
		const index = minuteData.findIndex((bar) => bar.time === openMs);
		if (index < 0) {
			pendingIndicators.set(openMs, { ...pendingIndicators.get(openMs), ...values });
			return;
		}
		Object.assign(minuteData[index], values);
		if (!chartInstance) return;
		if (currentTimeframe === '1m') {
			chartInstance.updateIndicators(openMs, values);
			return;
		}
		const intervalStart = getIntervalStart(openMs, currentTimeframe);
		const aggregated = aggregateCandles(
			minuteData.filter((bar) => bar.time >= intervalStart),
			currentTimeframe
		);
		const current = aggregated.find((bar) => bar.time === intervalStart);
		if (current) chartInstance.updateCandle(current);
	}

	function handleCandle(payload) {
		const time = toEpochMilliseconds(payload.time);
		const existingIndex = minuteData.findIndex((bar) => bar.time === time);
		const previous = minuteData[minuteData.length - 1];
		const existing = existingIndex >= 0 ? minuteData[existingIndex] : null;
		const bar = {
			...existing,
			time,
			open: Number(payload.open),
			high: Number(payload.high),
			low: Number(payload.low),
			close: Number(payload.close),
			volume: Number(payload.volume) || 0,
			openInterest: existing?.openInterest ?? previous?.openInterest ?? null,
			perpCvd: existing?.perpCvd ?? previous?.perpCvd ?? null,
			spotCvd: existing?.spotCvd ?? previous?.spotCvd ?? null,
			premium: existing?.premium ?? previous?.premium ?? null,
			fundingRate: existing?.fundingRate ?? null,
			fundingVenues: existing?.fundingVenues ?? 0,
			liquidations: existing?.liquidations ?? null,
			longLiquidations: existing?.longLiquidations ?? null,
			shortLiquidations: existing?.shortLiquidations ?? null,
			liquidationVenues: existing?.liquidationVenues ?? 0,
			liquidationPartial: existing?.liquidationPartial ?? true,
			...pendingIndicators.get(time)
		};
		pendingIndicators.delete(time);
		if (existingIndex >= 0) minuteData[existingIndex] = bar;
		else {
			minuteData.push(bar);
			minuteData.sort((left, right) => left.time - right.time);
			trimMinuteData();
		}
		if (!chartInstance) return;
		if (currentTimeframe === '1m') {
			if (existingIndex >= 0) chartInstance.updateCandle(bar);
			else chartInstance.addData(bar);
		} else {
			const bars = chartData();
			const active = bars[bars.length - 1];
			if (active) chartInstance.updateCandle(active);
		}
	}

	function handleHistorical(payload) {
		const rows = Array.isArray(payload.data) ? payload.data : [];
		dataLoadingProgress = { loaded: 0, total: rows.length, isLoading: rows.length > 0 };
		const historicalBars = rows
			.map((row) =>
				historicalRowToBar({
					...row,
					candle_open_time: toEpochMilliseconds(row.candle_open_time)
				})
			)
			.sort((left, right) => left.time - right.time);
		minuteData = mergeHistoricalAndLiveBars(historicalBars, minuteData, pendingIndicators).slice(
			-maxDataPoints
		);
		reloadChart();
		chartInstance?.forceRender();
		dataLoadingProgress = { loaded: rows.length, total: rows.length, isLoading: false };
	}

	function handleSystemEvent(payload) {
		if (payload.event !== 'daily_backfill') return;
		const day = payload.data?.day ?? 'previous day';
		if (payload.status === 'starting') {
			maintenanceEvent = { status: 'starting', message: `Reconciling ${day} trades…` };
			connectionStatus = 'maintenance';
		} else if (payload.status === 'completed') {
			maintenanceEvent = {
				status: 'completed',
				message: `Daily backfill complete (${payload.data?.inserted ?? 0} trades)`
			};
			connectionStatus = 'connected';
			clearTimeout(maintenanceTimer);
			maintenanceTimer = setTimeout(() => {
				maintenanceEvent = null;
			}, 5000);
		} else if (payload.status === 'failed') {
			maintenanceEvent = {
				status: 'failed',
				message: `Daily backfill failed: ${payload.details ?? 'see logs'}`
			};
			connectionStatus = 'error';
		}
	}

	function handleMessage(payload) {
		if (payload.type === 'protocol') return;
		if (payload.type === 'historical') return handleHistorical(payload);
		if (payload.type === 'candle') return handleCandle(payload);
		if (payload.type === 'open_interest_profile') {
			latestOpenInterestProfile = openInterestProfileMessageToState(payload);
			chartInstance?.setOpenInterestProfile(latestOpenInterestProfile);
			return;
		}
		if (payload.type === 'system') return handleSystemEvent(payload);
		const time = toEpochMilliseconds(payload.time);
		if (payload.type === 'derivatives') {
			updateIndicators(time, derivativeMetricsToBar(payload));
		} else if (payload.type === 'oi') {
			const value = Number(payload.value);
			if (Number.isFinite(value)) updateIndicators(time, { openInterest: value });
		} else if (payload.type === 'cvd') {
			const perpCvd = Number(payload.perp_cvd);
			const spotCvd = Number(payload.spot_cvd);
			updateIndicators(time, {
				perpCvd: Number.isFinite(perpCvd) ? perpCvd : null,
				spotCvd: Number.isFinite(spotCvd) ? spotCvd : null
			});
		} else if (payload.type === 'premium') {
			const premium = validatedPremiumBasisPoints(
				payload.basis_bps,
				payload.perp_price,
				payload.spot_price
			);
			if (premium !== null) updateIndicators(time, { premium });
		} else if (payload.type === 'bands') {
			updateIndicators(time, {
				vwap: Number(payload.vwap),
				bandStd: Number(payload.std),
				upperBand: Number(payload.outer_upper),
				lowerBand: Number(payload.outer_lower),
				innerUpperBand: Number(payload.inner_upper),
				innerLowerBand: Number(payload.inner_lower)
			});
		}
	}

	function initializeWebSocket() {
		marketDataClient?.disconnect();
		marketDataClient = new MarketDataClient({
			url: getWebSocketUrl(),
			reconnectDelayMs: 2000,
			shouldReconnect: () => isInitialized,
			onStatus: (status, attempts) => {
				connectionStatus = status;
				reconnectAttempts = attempts;
			},
			onError: (error) => console.error('[WebSocket]', error),
			onMessage: handleMessage
		});
		marketDataClient.connect();
	}

	function handleTimeframeChange(timeframe) {
		if (!chartInstance || timeframe === currentTimeframe) return;
		currentTimeframe = timeframe;
		chartInstance.clearData();
		reloadChart();
		chartInstance.setVisibleBars(getDefaultVisibleBars(timeframe));
		chartInstance.forceRender();
	}

	function handleResize() {
		if (!chartCanvas || !overlayCanvas || !chartContainer) return;
		const rect = chartContainer.getBoundingClientRect();
		const width = Math.floor(rect.width);
		const height = Math.floor(rect.height);
		chartInstance?.resize(width, height);
		overlayInstance?.handleResize(width, height);
	}

	onMount(() => {
		isInitialized = true;
		onResize = () => handleResize();
		window.addEventListener('resize', onResize);
		const timer = setTimeout(() => {
			const rect = chartContainer.getBoundingClientRect();
			chartInstance = new ChartRendererV2(chartCanvas, {
				width: Math.floor(rect.width),
				height: Math.floor(rect.height),
				candleColorMode,
				rightMargin: 80,
				bandsEnabled: deviationBandsEnabled,
				openInterestProfileEnabled,
				usSessionRangeEnabled,
				lastPriceEnabled,
				openInterestColor: '#38bdf8',
				openInterestWidth: 1.25,
				premiumPositiveColor: '#ef4444',
				premiumNegativeColor: '#22c55e'
			});
			overlayInstance = new OverlayCanvasV2(overlayCanvas, chartInstance);
			overlayInstance.setCrosshairEnabled(crosshairEnabled);
			if (latestOpenInterestProfile)
				chartInstance.setOpenInterestProfile(latestOpenInterestProfile);
			chartInstance.forceRender();
			initializeWebSocket();
		}, 50);
		return () => clearTimeout(timer);
	});

	onDestroy(() => {
		isInitialized = false;
		clearTimeout(maintenanceTimer);
		marketDataClient?.disconnect();
		overlayInstance?.destroy?.();
		chartInstance?.dispose?.();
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
			bind:candleColorMode
			onCandleColorModeChange={(mode) => {
				chartInstance?.setCandleColorMode(mode);
			}}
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
			bind:openInterestProfileEnabled
			onOpenInterestProfileToggle={(enabled) => {
				chartInstance?.setOpenInterestProfileEnabled(enabled);
			}}
			bind:usSessionRangeEnabled
			onUsSessionRangeToggle={(enabled) => {
				chartInstance?.setUsSessionRangeEnabled(enabled);
			}}
			bind:lastPriceEnabled
			onLastPriceToggle={(enabled) => {
				chartInstance?.setLastPriceEnabled(enabled);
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
