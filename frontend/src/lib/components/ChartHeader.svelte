<script>
	import { onMount } from 'svelte';

	// Prop for the current base symbol is not used for display anymore,
	// since the pair selector is the only control for the pair.
	// You can still pass a default if needed.

	// Binance logo path
	const binanceLogoPath = '/binance-logo.png';

	// Timeframe options
	let selectedTimeframe = '1m';
	const timeframes = ['15s', '1m', '5m', '15m', '30m', '1h'];

	// Pair selector options – base symbols only. We'll always append "USDT" when displaying.
	let selectedPair = 'BTC';
	const availablePairs = [
		'BTC',
		'ETH',
		'XRP',
		'SOL',
		'FARTCOIN',
		'ONDO',
		'LINK',
		'HYPE',
		'APTOS',
		'SUI',
		'FIL',
		'BERA',
		'CRV',
		'JUP',
		'DOGE',
		'SHIB',
		'TAO',
		'BITCOIN',
		'PEPE',
		'LTC'
	];

	// Mapping for pair logos (update paths as needed)
	const pairLogos = {
		BTC: '/bitcoin-btc-logo.png',
		ETH: '/ethereum-eth-logo.png',
		XRP: '/xrp-xrp-logo.png',
		SOL: '/solana-sol-logo.png',
		FARTCOIN: '/fartcoin-fartcoin-logo.png',
		ONDO: '/ondo-finance-ondo-logo.png',
		LINK: '/chainlink-link-logo.png',
		HYPE: '/hyperliquid-hype-logo.png',
		APTOS: '/aptos-apt-logo.png',
		SUI: '/sui-sui-logo.png',
		FIL: '/filecoin-fil-logo.png',
		BERA: '/berachain-bera-logo.png',
		CRV: '/curve-crv-logo.png',
		JUP: '/jupiter-ag-jup-logo.png',
		DOGE: '/dogecoin-doge-logo.png',
		SHIB: '/shiba-inu-shib-logo.png',
		TAO: '/bittensor-tao-logo.png',
		BITCOIN: '/hpos10i-bitcoin-logo.png',
		PEPE: '/pepe-pepe-logo.png',
		LTC: '/litecoin-ltc-logo.png'
	};

	// Time Bar Canvas Setup (for the horizontal session bar)
	const canvasWidth = 504;
	const canvasHeight = 17;
	let timeBarCanvas;
	let dpr = 1;
	function getSessionColor(hour) {
		const inAsia = hour >= 0 && hour < 9;
		const inLondon = hour >= 8 && hour < 17;
		const inNY = hour >= 13 && hour < 22;
		if (inAsia && inLondon) return '#FF00FF';
		if (inLondon && inNY) return '#00FFFF';
		if (inAsia) return '#FF0000';
		if (inLondon) return '#0000FF';
		if (inNY) return '#00FF00';
		return 'transparent';
	}
	function drawTimeBar() {
		if (!timeBarCanvas) return;
		const ctx = timeBarCanvas.getContext('2d');
		dpr = (typeof window !== 'undefined' && window.devicePixelRatio) || 1;
		timeBarCanvas.width = canvasWidth * dpr;
		timeBarCanvas.height = canvasHeight * dpr;
		timeBarCanvas.style.width = canvasWidth + 'px';
		timeBarCanvas.style.height = canvasHeight + 'px';
		ctx.imageSmoothingEnabled = false;
		ctx.mozImageSmoothingEnabled = false;
		ctx.webkitImageSmoothingEnabled = false;
		ctx.msImageSmoothingEnabled = false;
		ctx.clearRect(0, 0, timeBarCanvas.width, timeBarCanvas.height);
		const blockWidth = 21 * dpr;
		const totalHeight = canvasHeight * dpr;
		for (let hr = 0; hr < 24; hr++) {
			const x = hr * blockWidth;
			const color = getSessionColor(hr);
			if (color !== 'transparent') {
				ctx.fillStyle = color;
				ctx.fillRect(x, 0, blockWidth, totalHeight);
			}
		}
		ctx.fillStyle = '#FFFFFF';
		const lineY = Math.floor(totalHeight / 2);
		ctx.fillRect(0, lineY, timeBarCanvas.width, 1);
		ctx.fillRect(0, 0, 1, totalHeight);
		ctx.fillRect(timeBarCanvas.width - 1, 0, 1, totalHeight);
	}
	onMount(() => {
		drawTimeBar();
	});
	function handleTimeframeChange(e) {
		selectedTimeframe = e.target.value;
		console.log('Timeframe changed to:', selectedTimeframe);
	}
	function handlePairChange(e) {
		selectedPair = e.target.value;
		console.log('Pair changed to:', selectedPair);
	}
</script>

<!-- Header structure:
     1. Binance logo and "Binance" text
     2. Pair selector box (with pair logo on left, displays e.g. "BTCUSDT")
     3. Timeframe selector box (with MDI finance icon on left)
     4. Horizontal session bar (canvas)
     5. Live indicator (green circle)
-->
<div class="chart-header">
	<div class="binance-brand">
		<img src={binanceLogoPath} alt="Binance" class="binance-logo" />
		<span class="binance-text">Binance</span>
	</div>

	<!-- Pair selector with logo -->
	<div class="pair-dropdown">
		<div class="custom-select pair-select">
			<img src={pairLogos[selectedPair]} alt="{selectedPair} logo" class="pair-logo" />
			<select bind:value={selectedPair} on:change={handlePairChange}>
				{#each availablePairs as p}
					<option value={p}>{p}USDT</option>
				{/each}
			</select>
		</div>
	</div>

	<!-- Timeframe selector with finance icon -->
	<div class="timeframe-dropdown">
		<div class="custom-select">
			<i class="mdi mdi-finance"></i>
			<select bind:value={selectedTimeframe} on:change={handleTimeframeChange}>
				{#each timeframes as tf}
					<option value={tf}>{tf}</option>
				{/each}
			</select>
		</div>
	</div>

	<!-- Time-of-day session bar -->
	<canvas bind:this={timeBarCanvas} class="time-bar-canvas"></canvas>

	<!-- Live indicator (green circle) -->
	<div class="live-indicator"></div>
</div>

<style>
	.chart-header {
		position: absolute;
		top: 0;
		left: 0;
		right: 0;
		z-index: 10;
		display: flex;
		align-items: center;
		gap: 15px;
		padding: 10px;
		background-color: transparent !important;
		cursor: crosshair !important;
		font-family: sans-serif;
		color: inherit;
	}
	.binance-brand {
		display: flex;
		align-items: center;
	}
	.binance-logo {
		width: 20px;
		height: 20px;
		margin-right: 6px;
	}
	.binance-text {
		margin-right: 10px;
	}
	.custom-select {
		position: relative;
		display: inline-block;
	}
	.custom-select select {
		background: none;
		border: none;
		color: inherit;
		cursor: pointer;
		font-size: 1em;
		padding: 5px 10px;
		border-radius: 4px;
		outline: none;
		appearance: none;
		/* leave space for the icon */
		padding-left: 30px;
	}
	/* Finance icon in timeframe selector */
	.custom-select i.mdi {
		position: absolute;
		left: 8px;
		top: 50%;
		transform: translateY(-50%);
		pointer-events: none;
	}
	/* Pair selector styling with pair logo */
	.pair-select .pair-logo {
		position: absolute;
		left: 8px;
		top: 50%;
		transform: translateY(-50%);
		width: 16px;
		height: 16px;
		pointer-events: none;
	}
	.pair-select select {
		padding-left: 30px;
	}
	.time-bar-canvas {
		width: 504px;
		height: 17px;
	}
	.live-indicator {
		width: 12px;
		height: 12px;
		border-radius: 50%;
		background-color: green;
	}
</style>
