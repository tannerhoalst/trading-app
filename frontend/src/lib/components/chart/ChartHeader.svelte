<script>
	import { MARKETS } from '#lib/market/markets.js';
	import { onMount } from 'svelte';
	import { DEFAULT_TIMEFRAME } from '#lib/market/timeframes.js';
	import { getTradingSessionColorForUtcHour } from '#lib/shared/tradingSessions.js';
	import HeaderButton from './HeaderButton.svelte';
	import ConnectionStatus from './ConnectionStatus.svelte';

	export let orderBookEnabled = false;
	export let bookBand = 0;
	export let bookNormalized = true;
	export let onOrderBookChange = () => {};
	export let connectionStatus = 'disconnected';
	export let reconnectAttempts = 0;
	export let maxReconnectAttempts = Number.POSITIVE_INFINITY;
	export let crosshairEnabled = false;
	export let onCrosshairToggle = () => {};
	export let rollingDeviationBandsEnabled = false;
	export let onRollingDeviationBandsToggle = () => {};
	export let showOpenInterestChanges = true;
	export let showHurst = true;
	export let openInterestProfileEnabled = false;
	export let onOpenInterestProfileToggle = () => {};
	export let usSessionRangeEnabled = false;
	export let onUsSessionRangeToggle = () => {};
	export let lastPriceEnabled = false;
	export let onLastPriceToggle = () => {};
	export let selectedTimeframe = DEFAULT_TIMEFRAME;
	export let onTimeframeChange = () => {};

	const timeframes = ['1m', '5m', '15m', '30m', '1h'];

	export let selectedPair = 'BTCUSDT';
	export let enabledSymbols = MARKETS.map((market) => market.symbol);
	/** @type {(symbol: string) => void} */
	export let onPairChange = () => {};
	$: selectedMarket = MARKETS.find((market) => market.symbol === selectedPair) ?? MARKETS[0];
	let showPairMenu = false;
	let showTimeframeMenu = false;
	let showSettingsMenu = false;

	const canvasHeight = 13;
	let timeBarCanvas;
	let timeBarContainer;

	function drawTimeBar() {
		if (!timeBarCanvas || !timeBarContainer) return;
		const ctx = timeBarCanvas.getContext('2d');
		if (!ctx) return;
		const dpr = window.devicePixelRatio || 1;
		const canvasWidth = timeBarContainer.getBoundingClientRect().width;
		const nowUTC = new Date();

		const sessionBarHeight = 5;
		const indicatorHeight = 9;

		timeBarCanvas.width = Math.max(1, Math.round(canvasWidth * dpr));
		timeBarCanvas.height = canvasHeight * dpr;

		ctx.imageSmoothingEnabled = false;
		ctx.clearRect(0, 0, timeBarCanvas.width, timeBarCanvas.height);

		const totalWidth = timeBarCanvas.width;
		const sessionY = Math.floor((canvasHeight * dpr - sessionBarHeight * dpr) / 2);
		const blockWidth = totalWidth / 24;

		for (let hr = 0; hr < 24; hr++) {
			const x = Math.round(hr * blockWidth);
			const nextX = Math.round((hr + 1) * blockWidth);
			ctx.fillStyle = getTradingSessionColorForUtcHour(hr, nowUTC.getTime());
			ctx.fillRect(x, sessionY, nextX - x, sessionBarHeight * dpr);
		}

		// Horizontal line through session bar
		ctx.fillStyle = '#FFFFFF';
		const centerY = sessionY + Math.floor((sessionBarHeight * dpr) / 2);
		ctx.fillRect(0, centerY, totalWidth, 1);

		// Start/end vertical bars
		ctx.fillRect(0, 0, 1, canvasHeight * dpr);
		ctx.fillRect(totalWidth - 1, 0, 1, canvasHeight * dpr);

		// Current time vertical line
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
		const observer = new ResizeObserver(drawTimeBar);
		observer.observe(timeBarContainer);
		window.addEventListener('resize', drawTimeBar);
		return () => {
			clearInterval(interval);
			observer.disconnect();
			window.removeEventListener('resize', drawTimeBar);
		};
	});

	function handleTimeframeChange(tf) {
		if (selectedTimeframe !== tf) {
			selectedTimeframe = tf;
			onTimeframeChange(tf);
		}
		showTimeframeMenu = false;
	}

	function handlePairChange(pair) {
		if (selectedPair !== pair) onPairChange(pair);
		showPairMenu = false;
	}

	function handleCrosshairToggle() {
		crosshairEnabled = !crosshairEnabled;
		onCrosshairToggle(crosshairEnabled);
	}

	function handleOpenInterestProfileToggle() {
		openInterestProfileEnabled = !openInterestProfileEnabled;
		onOpenInterestProfileToggle(openInterestProfileEnabled);
	}

	function handleRollingDeviationBandsToggle() {
		rollingDeviationBandsEnabled = !rollingDeviationBandsEnabled;
		onRollingDeviationBandsToggle(rollingDeviationBandsEnabled);
	}

	function handleUsSessionRangeToggle() {
		usSessionRangeEnabled = !usSessionRangeEnabled;
		onUsSessionRangeToggle(usSessionRangeEnabled);
	}

	function handleLastPriceToggle() {
		lastPriceEnabled = !lastPriceEnabled;
		onLastPriceToggle(lastPriceEnabled);
	}
</script>

<!-- Unified horizontal header row -->
<div class="chart-header">
	<!-- Pair selector -->
	<HeaderButton
		label={`${selectedMarket.name} market`}
		bind:showMenu={showPairMenu}
		alignMenu="left"
	>
		<div slot="content" class="button-content">
			{#if selectedMarket.logo}<img
					src={selectedMarket.logo}
					alt={selectedMarket.base}
					class="coin-logo"
				/>
			{:else}<span class="coin-symbol">{selectedMarket.base}</span>{/if}
		</div>
		<div slot="menu" class="menu-content">
			{#each MARKETS.filter( (market) => enabledSymbols.includes(market.symbol) ) as market (market.symbol)}
				<button
					class="menu-item"
					on:click={() => handlePairChange(market.symbol)}
					aria-pressed={selectedPair === market.symbol}
				>
					<span>{market.name} · {market.base}/USDT Perp</span>
				</button>
			{/each}
		</div>
	</HeaderButton>

	<!-- Settings/Lab button -->
	<HeaderButton label="Chart settings" bind:showMenu={showSettingsMenu} alignMenu="left">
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
			<label class="menu-item"
				>Open Interest
				<select aria-label="Open Interest display" bind:value={showOpenInterestChanges}>
					<option value={true}>Line + candle changes</option>
					<option value={false}>Line only</option>
				</select>
			</label>
			<button
				class="menu-item"
				aria-pressed={showHurst}
				aria-label="Hurst Exponent (5m)"
				on:click={() => (showHurst = !showHurst)}
			>
				<span class="checkbox">{showHurst ? '[x]' : '[ ]'}</span>
				<span>Hurst Exponent (5m)</span>
			</button>
			<button
				class="menu-item"
				aria-pressed={orderBookEnabled}
				on:click={() => {
					orderBookEnabled = !orderBookEnabled;
					onOrderBookChange();
				}}
			>
				<span class="checkbox">{orderBookEnabled ? '[x]' : '[ ]'}</span><span
					>Order book / order flow</span
				>
			</button>
			{#if orderBookEnabled}
				<label
					class="menu-item"
					title="Binance BTC perpetual. Time-weighted imbalance; missing coverage produces gaps."
					>Book depth
					<select
						bind:value={bookBand}
						on:change={onOrderBookChange}
						aria-label="Order book depth band"
					>
						<option value={0}>Best quote</option><option value={1}>1 bp</option><option value={2}
							>5 bp</option
						><option value={3}>10 bp</option>
					</select>
				</label>
				<label
					class="menu-item"
					title="OFI sums atomic message changes within each candle. Normalization divides by time-weighted mean best-quote depth."
				>
					<input
						type="checkbox"
						bind:checked={bookNormalized}
						on:change={onOrderBookChange}
					/>Depth-normalized OFI
				</label>
			{/if}
			<button class="menu-item" on:click={handleCrosshairToggle}>
				<span class="checkbox">{crosshairEnabled ? '[x]' : '[ ]'}</span>
				<span>Crosshair</span>
			</button>
			<button
				class="menu-item"
				aria-label="Rolling Deviation Bands"
				aria-pressed={rollingDeviationBandsEnabled}
				on:click={handleRollingDeviationBandsToggle}
			>
				<span class="checkbox">{rollingDeviationBandsEnabled ? '[x]' : '[ ]'}</span>
				<span>Rolling Deviation Bands</span>
			</button>
			<button class="menu-item" on:click={handleOpenInterestProfileToggle}>
				<span class="checkbox">{openInterestProfileEnabled ? '[x]' : '[ ]'}</span>
				<span>Open Interest Profile</span>
			</button>
			<button class="menu-item" on:click={handleUsSessionRangeToggle}>
				<span class="checkbox">{usSessionRangeEnabled ? '[x]' : '[ ]'}</span>
				<span>US Session Range</span>
			</button>
			<button class="menu-item" on:click={handleLastPriceToggle}>
				<span class="checkbox">{lastPriceEnabled ? '[x]' : '[ ]'}</span>
				<span>Last Price</span>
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
	<div
		bind:this={timeBarContainer}
		class="time-bar-container"
		role="img"
		aria-label="24-hour trading sessions (UTC)"
	>
		<canvas bind:this={timeBarCanvas} class="time-bar-canvas" aria-hidden="true"></canvas>
	</div>

	<!-- Connection status button -->
	<div class="connection-button">
		<ConnectionStatus
			symbol={selectedPair}
			status={connectionStatus}
			{reconnectAttempts}
			{maxReconnectAttempts}
		/>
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
		gap: 8px;
		padding: 1px 6px;
		font-family: Inter, ui-sans-serif, system-ui, sans-serif;
		color: #fff;
		height: 30px;
		background-color: transparent;
	}

	.chart-header * {
		max-height: 20px;
		font-size: 12px;
		line-height: 20px;
	}

	.time-bar-container {
		flex: 1 1 0;
		min-width: 0;
	}

	.time-bar-canvas {
		display: block;
		width: 100%;
		height: 13px;
	}

	.button-content {
		display: flex;
		align-items: center;
		gap: 0.25rem;
	}

	.coin-symbol {
		width: 18px;
		font-size: 10px;
		text-align: center;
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
		flex: 0 0 auto;
	}
</style>
