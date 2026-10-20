<script>
	import { MARKETS } from '$lib/market/markets.js';
	import { onMount } from 'svelte';
	import { ChartRenderer } from '$lib/chart/core/ChartRenderer.js';
	import { ChartController } from '$lib/chart/core/ChartController.js';
	import { ChartInteraction } from '$lib/chart/interaction/ChartInteraction.js';
	import ChartHeader from './ChartHeader.svelte';
	import { getWebSocketUrl } from '$lib/market/config.js';
	import { DEFAULT_TIMEFRAME } from '$lib/market/timeframes.js';

	/** @type {HTMLCanvasElement} */
	let chartCanvas;
	/** @type {HTMLCanvasElement} */
	let overlayCanvas;
	/** @type {HTMLDivElement} */
	let chartContainer;
	/** @type {ChartRenderer | undefined} */
	let chartInstance;
	/** @type {ChartInteraction | undefined} */
	let overlayInstance;
	/** @type {ChartController | undefined} */
	let controller;
	let connectionStatus = 'disconnected';
	let reconnectAttempts = 0;
	const maxReconnectAttempts = Number.POSITIVE_INFINITY;
	let loading = true;
	let selectedPair = 'BTCUSDT';
	let enabledSymbols = MARKETS.map((market) => market.symbol);
	/** @type {{ status: string, message: string } | null} */
	let maintenanceEvent = null;
	/** @type {ReturnType<typeof setTimeout> | undefined} */
	let maintenanceTimer;
	let currentTimeframe = DEFAULT_TIMEFRAME;
	let crosshairEnabled = false;
	let deviationBandsEnabled = false;
	let rollingDeviationBandsEnabled = false;
	let openInterestProfileEnabled = false;
	let usSessionRangeEnabled = false;
	let lastPriceEnabled = false;
	let flowBackgroundMode = 'exhaustion';
	let flowStatus = 'unavailable';

	function handleSystemEvent(payload) {
		if (payload.event !== 'daily_backfill') return;
		clearTimeout(maintenanceTimer);
		const day = payload.data?.day ?? 'previous day';
		const messages = {
			starting: `Reconciling ${day} trades…`,
			completed: `Daily backfill complete (${payload.data?.inserted ?? 0} trades)`,
			failed: `Daily backfill failed: ${payload.details ?? 'see logs'}`
		};
		if (!messages[payload.status]) return;
		maintenanceEvent = { status: payload.status, message: messages[payload.status] };
		if (payload.status === 'completed')
			maintenanceTimer = setTimeout(() => {
				maintenanceEvent = null;
			}, 5000);
	}

	function handleTimeframeChange(timeframe) {
		if (!controller || timeframe === currentTimeframe) return;
		currentTimeframe = timeframe;
		controller.setTimeframe(timeframe);
	}

	function handlePairChange(symbol) {
		const market = MARKETS.find((market) => market.symbol === symbol);
		if (!market || !controller || symbol === selectedPair) return;
		selectedPair = symbol;
		loading = true;
		clearTimeout(maintenanceTimer);
		maintenanceEvent = null;
		controller.setMarket(getWebSocketUrl(symbol), symbol, market.priceDecimals);
	}

	onMount(() => {
		const rect = chartContainer.getBoundingClientRect();
		chartInstance = new ChartRenderer(chartCanvas, {
			width: Math.max(1, Math.floor(rect.width)),
			height: Math.max(1, Math.floor(rect.height)),
			rightMargin: 80,
			bandsEnabled: deviationBandsEnabled,
			rollingBandsEnabled: rollingDeviationBandsEnabled,
			openInterestProfileEnabled,
			usSessionRangeEnabled,
			lastPriceEnabled
		});
		overlayInstance = new ChartInteraction(overlayCanvas, chartInstance);
		overlayInstance.setCrosshairEnabled(crosshairEnabled);
		const resize = () => {
			const bounds = chartContainer.getBoundingClientRect();
			const width = Math.max(1, Math.floor(bounds.width));
			const height = Math.max(1, Math.floor(bounds.height));
			chartInstance?.resize(width, height);
			overlayInstance?.handleResize(width, height);
		};
		const observer = new ResizeObserver(resize);
		observer.observe(chartContainer);
		window.addEventListener('resize', resize);
		controller = new ChartController({
			renderer: chartInstance,
			url: getWebSocketUrl(selectedPair),
			symbol: selectedPair,
			onStatus: (status, attempts) => {
				connectionStatus = status;
				reconnectAttempts = attempts;
			},
			onError: (error) => console.error('[Market data]', error),
			onSystem: handleSystemEvent,
			onProtocol: (message) => {
				if (Array.isArray(message.available_symbols)) enabledSymbols = message.available_symbols;
			},
			onData: () => {
				loading = false;
				flowStatus = controller?.store.bars.at(-1)?.flowExhaustion?.status ?? 'unavailable';
			}
		});
		controller.connect();
		return () => {
			clearTimeout(maintenanceTimer);
			observer.disconnect();
			window.removeEventListener('resize', resize);
			controller?.destroy();
			overlayInstance?.destroy();
			chartInstance?.destroy();
		};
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
			{selectedPair}
			{enabledSymbols}
			onPairChange={handlePairChange}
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
			bind:openInterestProfileEnabled
			bind:rollingDeviationBandsEnabled
			onRollingDeviationBandsToggle={(enabled) => {
				chartInstance?.setRollingBandsEnabled(enabled);
			}}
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
	<div class="flow-legend">
		<label>
			<span>OI background</span>
			<select
				aria-label="Open interest background strategy"
				bind:value={flowBackgroundMode}
				onchange={() => chartInstance?.setFlowBackgroundMode(flowBackgroundMode)}
			>
				<option value="exhaustion">Flow exhaustion</option>
				<option value="original">Original CVD</option>
			</select>
		</label>
		{#if flowBackgroundMode === 'exhaustion'}
			<span class="cyan">Cyan: oversold setup</span>
			<span class="red">Red: overbought setup</span>
			<span
				title="Triangles appear after a candle closes through the previous three-candle high or low with improving flow. Setups alone are not entry signals."
				>▲ / ▼ confirmed turns</span
			>
			<span
				class="flow-note"
				title="One-hour spot/perp buying and selling pressure, compared with the previous three days; price stretch relative to a six-hour volume-weighted mean. The current candle's shading is provisional."
			>
				{flowStatus === 'ready'
					? 'Live shading provisional'
					: flowStatus === 'warming'
						? 'Warming flow history…'
						: 'Waiting for flow volume history…'}
			</span>
		{:else}
			<span>1,440-candle cumulative perp − spot range</span>
		{/if}
	</div>
	<div class="chart-area" bind:this={chartContainer}>
		<canvas bind:this={chartCanvas} class="chart-canvas"></canvas>
		<canvas bind:this={overlayCanvas} class="overlay-canvas"></canvas>
		{#if loading}
			<div class="loading-indicator">Loading market data…</div>
		{/if}
	</div>
</div>

<style>
	.flow-legend {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 6px 16px;
		padding: 5px 10px;
		color: #939aa5;
		font-size: 10px;
		border-bottom: 1px solid #22252b;
	}
	.flow-legend label {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.flow-legend select {
		background: #11151a;
		color: #ddd;
		border: 1px solid #343941;
		border-radius: 3px;
		padding: 2px 4px;
		font: inherit;
	}
	.cyan {
		color: #2596be;
	}
	.red {
		color: #e45c68;
	}
	.flow-note {
		margin-left: auto;
	}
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
		background: transparent;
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
