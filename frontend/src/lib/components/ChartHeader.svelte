<script>
	import { onMount } from 'svelte';
	import { DEFAULT_TIMEFRAME } from '$lib/utils/timeframeAggregator.js';
	import { getTradingSessionColorForUtcHour } from '$lib/utils/tradingSessions.js';
	import HeaderButton from './HeaderButton.svelte';
	import ConnectionStatus from './ConnectionStatus.svelte';

	export let connectionStatus = 'disconnected';
	export let reconnectAttempts = 0;
	export let maxReconnectAttempts = Number.POSITIVE_INFINITY;
	export let crosshairEnabled = true;
	export let onCrosshairToggle = () => {};
	export let deviationBandsEnabled = true;
	export let onDeviationBandsToggle = () => {};
	export let volumeProfileEnabled = true;
	export let onVolumeProfileToggle = () => {};
	export let usSessionRangeEnabled = true;
	export let onUsSessionRangeToggle = () => {};
	export let selectedTimeframe = DEFAULT_TIMEFRAME;
	export let onTimeframeChange = () => {};

	const timeframes = ['1m', '5m', '15m', '30m'];

	let selectedPair = 'BTC';
	let showPairMenu = false;
	let showTimeframeMenu = false;
	let showSettingsMenu = false;

	// The collector is intentionally BTC-only. Do not present unsupported symbols as selectable.
	const availablePairs = ['BTC'];

	const pairLogos = { BTC: '/bitcoin-btc-logo.png' };

	const canvasWidth = 1140;
	const canvasHeight = 17;
	let timeBarCanvas;
	let dpr = 1;

	function drawTimeBar() {
		if (!timeBarCanvas) return;
		const ctx = timeBarCanvas.getContext('2d');
		dpr = (typeof window !== 'undefined' && window.devicePixelRatio) || 1;

		const sessionBarHeight = 7;
		const indicatorHeight = 11;

		timeBarCanvas.width = canvasWidth * dpr;
		timeBarCanvas.height = canvasHeight * dpr;
		timeBarCanvas.style.width = canvasWidth + 'px';
		timeBarCanvas.style.height = '12px';

		ctx.imageSmoothingEnabled = false;
		ctx.clearRect(0, 0, timeBarCanvas.width, timeBarCanvas.height);

		const totalWidth = canvasWidth * dpr;
		const sessionY = Math.floor((canvasHeight * dpr - sessionBarHeight * dpr) / 2);
		const blockWidth = totalWidth / 24;

		for (let hr = 0; hr < 24; hr++) {
			const x = hr * blockWidth;
			ctx.fillStyle = getTradingSessionColorForUtcHour(hr);
			ctx.fillRect(x, sessionY, blockWidth, sessionBarHeight * dpr);
		}

		// Horizontal line through session bar
		ctx.fillStyle = '#FFFFFF';
		const centerY = sessionY + Math.floor((sessionBarHeight * dpr) / 2);
		ctx.fillRect(0, centerY, totalWidth, 1);

		// Start/end vertical bars
		ctx.fillRect(0, 0, 1, canvasHeight * dpr);
		ctx.fillRect(totalWidth - 1, 0, 1, canvasHeight * dpr);

		// Current time vertical line
		const nowUTC = new Date();
		const secondsToday =
			nowUTC.getUTCHours() * 3600 + nowUTC.getUTCMinutes() * 60 + nowUTC.getUTCSeconds();
		const percentDay = secondsToday / 86400;
		const xPos = Math.floor(percentDay * totalWidth);

		const indicatorTop = Math.floor((canvasHeight * dpr - indicatorHeight * dpr) / 2);
		ctx.fillRect(xPos, indicatorTop, 1, indicatorHeight * dpr);
	}

	onMount(() => {
		drawTimeBar();
		const interval = setInterval(drawTimeBar, 90000); // 1.5 minutes
		return () => clearInterval(interval);
	});

	function handleTimeframeChange(tf) {
		if (selectedTimeframe !== tf) {
			selectedTimeframe = tf;
			onTimeframeChange(tf);
		}
		showTimeframeMenu = false;
	}

	function handlePairChange(pair) {
		selectedPair = pair;
		showPairMenu = false;
	}

	function handleCrosshairToggle() {
		crosshairEnabled = !crosshairEnabled;
		onCrosshairToggle(crosshairEnabled);
	}

	function handleDeviationBandsToggle() {
		deviationBandsEnabled = !deviationBandsEnabled;
		onDeviationBandsToggle(deviationBandsEnabled);
	}

	function handleVolumeProfileToggle() {
		volumeProfileEnabled = !volumeProfileEnabled;
		onVolumeProfileToggle(volumeProfileEnabled);
	}

	function handleUsSessionRangeToggle() {
		usSessionRangeEnabled = !usSessionRangeEnabled;
		onUsSessionRangeToggle(usSessionRangeEnabled);
	}
</script>

<!-- Unified horizontal header row -->
<div class="chart-header">
	<!-- Pair selector -->
	<HeaderButton bind:showMenu={showPairMenu} alignMenu="left">
		<div slot="content" class="button-content">
			<img src={pairLogos[selectedPair]} alt={selectedPair} class="coin-logo" />
			<span>{selectedPair}USDT</span>
		</div>
		<div slot="menu" class="menu-content">
			{#each availablePairs as pair (pair)}
				<button class="menu-item" on:click={() => handlePairChange(pair)}>
					<img src={pairLogos[pair]} alt={pair} class="coin-logo" />
					<span>{pair}USDT</span>
				</button>
			{/each}
		</div>
	</HeaderButton>

	<!-- Settings/Lab button -->
	<HeaderButton bind:showMenu={showSettingsMenu} alignMenu="left">
		<div slot="content" class="button-content">
			<svg class="lab-icon" viewBox="0 0 24 24" width="16" height="16">
				<!-- Lab beaker/flask icon with finance twist -->
				<path
					d="M 9 2 L 9 8 L 5 18 C 4.5 19.5 5.5 21 7 21 L 17 21 C 18.5 21 19.5 19.5 19 18 L 15 8 L 15 2"
					stroke="currentColor"
					stroke-width="1.5"
					fill="none"
					stroke-linecap="round"
					stroke-linejoin="round"
				/>
				<!-- Top opening -->
				<path d="M 7 2 L 17 2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
				<!-- Liquid/chart lines inside -->
				<path d="M 7 15 L 17 15" stroke="currentColor" stroke-width="1" opacity="0.5" />
				<path
					d="M 8 12 L 10 14 L 12 11 L 14 13 L 16 12"
					stroke="currentColor"
					stroke-width="1"
					fill="none"
					opacity="0.7"
				/>
			</svg>
		</div>
		<div slot="menu" class="menu-content settings-menu">
			<button class="menu-item" on:click={handleCrosshairToggle}>
				<span class="checkbox">{crosshairEnabled ? '[x]' : '[ ]'}</span>
				<span>Crosshair</span>
			</button>
			<button class="menu-item" on:click={handleDeviationBandsToggle}>
				<span class="checkbox">{deviationBandsEnabled ? '[x]' : '[ ]'}</span>
				<span>Deviation Bands</span>
			</button>
			<button class="menu-item" on:click={handleVolumeProfileToggle}>
				<span class="checkbox">{volumeProfileEnabled ? '[x]' : '[ ]'}</span>
				<span>Volume Profile</span>
			</button>
			<button class="menu-item" on:click={handleUsSessionRangeToggle}>
				<span class="checkbox">{usSessionRangeEnabled ? '[x]' : '[ ]'}</span>
				<span>US Session Range</span>
			</button>
		</div>
	</HeaderButton>

	<!-- Timeframe selector -->
	<HeaderButton bind:showMenu={showTimeframeMenu} alignMenu="left">
		<div slot="content" class="button-content">
			<span>{selectedTimeframe}</span>
		</div>
		<div slot="menu" class="menu-content">
			{#each timeframes as tf (tf)}
				<button class="menu-item" on:click={() => handleTimeframeChange(tf)}>
					{tf}
				</button>
			{/each}
		</div>
	</HeaderButton>

	<!-- Time-of-day canvas bar -->
	<canvas bind:this={timeBarCanvas} class="time-bar-canvas"></canvas>

	<!-- Connection status button -->
	<div class="connection-button">
		<ConnectionStatus status={connectionStatus} {reconnectAttempts} {maxReconnectAttempts} />
	</div>
</div>

<style>
	.chart-header {
		position: relative;
		z-index: 10;
		display: flex;
		box-sizing: border-box;
		width: 100%;
		flex: 0 0 30px;
		flex-direction: row;
		align-items: center;
		gap: 10px;
		padding-left: 6px;
		padding-top: 1px;
		padding-bottom: 1px;
		font-family: sans-serif;
		color: #fff;
		height: 30px;
		background-color: #000;
	}

	.chart-header * {
		max-height: 20px;
		font-size: 12px;
		line-height: 20px;
	}

	.time-bar-canvas {
		display: block;
		width: 960px;
		height: 12px;
	}

	.button-content {
		display: flex;
		align-items: center;
		gap: 0.25rem;
	}

	.coin-logo {
		width: 14px;
		height: 14px;
	}

	.lab-icon {
		color: rgb(209, 213, 219);
		width: 16px;
		height: 16px;
	}

	.menu-content {
		max-height: 300px;
		overflow-y: auto;
		padding: 4px;
	}

	.menu-item {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 6px 8px;
		background: transparent;
		border: none;
		color: rgb(209, 213, 219);
		font-size: 12px;
		text-align: left;
		cursor: pointer;
		border-radius: 4px;
		transition: background-color 0.15s;
		white-space: nowrap;
	}

	.menu-item:hover {
		background-color: rgba(255, 255, 255, 0.1);
	}

	.settings-menu {
		min-width: 180px;
	}

	.checkbox {
		margin-right: 4px;
		font-family: monospace;
	}

	.connection-button {
		margin-left: auto;
		margin-right: 10px;
	}
</style>
