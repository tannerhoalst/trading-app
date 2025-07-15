<script>
	import { onMount } from 'svelte';

	export let pair = "BTC/USD";
	export let connectionStatus = 'disconnected';

	const binanceLogoPath = '/binance-logo.png';

	let selectedTimeframe = '1m';
	const timeframes = ['15s', '1m', '5m', '15m', '30m', '1h'];

	// Extract the base currency from the pair (e.g., "BTC" from "BTC/USD")
	$: baseCurrency = pair.split('/')[0];
	$: selectedPair = baseCurrency || 'BTC';
	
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

	const canvasWidth = 1140;
	const canvasHeight = 17;
	let timeBarCanvas;
	let dpr = 1;

	function getSessionColor(hour) {
		const inAsia = hour >= 0 && hour < 9;
		const inLondon = hour >= 8 && hour < 17;
		const inNY = hour >= 13 && hour < 22;

		if (inAsia && inLondon) return '#FF00FF';
		else if (inLondon && inNY) return '#00FFFF';
		else if (inAsia) return '#FF0000';
		else if (inLondon) return '#0000FF';
		else if (inNY) return '#00FF00';
		else return 'transparent';
	}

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
			const color = getSessionColor(hr);
			if (color !== 'transparent') {
				ctx.fillStyle = color;
				ctx.fillRect(x, sessionY, blockWidth, sessionBarHeight * dpr);
			}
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

	function handleTimeframeChange(e) {
		selectedTimeframe = e.target.value;
	}

	function handlePairChange(e) {
		selectedPair = e.target.value;
	}
	
	// Get connection status color
	$: statusColor = 
	  connectionStatus === 'connected' ? '#00c853' :
	  connectionStatus === 'connecting' ? '#ff9800' :
	  connectionStatus === 'disconnected' ? '#9e9e9e' : 
	  '#f44336'; // error state
</script>

<!-- Unified horizontal header row -->
<div class="chart-header">
	<!-- Binance logo + name -->
	<div class="binance-brand">
		<img src={binanceLogoPath} alt="Binance" class="binance-logo" />
		<span class="binance-text">Binance</span>
	</div>

	<!-- Current pair display -->
	<div class="current-pair">
		{pair}
	</div>

	<!-- Pair selector -->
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

	<!-- Timeframe selector -->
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

	<!-- Time-of-day canvas bar -->
	<canvas bind:this={timeBarCanvas} class="time-bar-canvas"></canvas>

	<!-- Connection status -->
	<div class="connection-status">
		<div class="status-indicator" style="background-color: {statusColor}"></div>
		<span class="status-text">{connectionStatus}</span>
	</div>
</div>

<style>
	.chart-header {
		position: absolute;
		top: 0;
		left: 0;
		right: 0;
		z-index: 10;
		display: flex;
		flex-direction: row;
		align-items: center;
		gap: 10px;
		padding-left: 6px;
		font-family: sans-serif;
		color: inherit;
		height: 30px;
		background-color: #000;
		border-bottom: 1px solid #333;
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

	.binance-brand {
		display: flex;
		align-items: center;
	}

	.binance-logo {
		width: 16px;
		height: 16px;
		margin-right: 4px;
	}

	.binance-text {
		margin-right: 8px;
	}
	
	.current-pair {
		font-weight: bold;
		margin-right: 8px;
		color: #fff;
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
		font-size: 12px;
		padding: 0 5px 0 22px;
		border-radius: 4px;
		outline: none;
		appearance: none;
		height: 20px;
		line-height: 20px;
	}

	.custom-select i.mdi {
		position: absolute;
		left: 6px;
		top: 50%;
		transform: translateY(-50%);
		pointer-events: none;
		font-size: 12px;
	}

	.pair-select .pair-logo {
		position: absolute;
		left: 6px;
		top: 50%;
		transform: translateY(-50%);
		width: 16px;
		height: 16px;
		pointer-events: none;
	}

	.pair-select select {
		padding-left: 22px;
	}

	.connection-status {
		display: flex;
		align-items: center;
		gap: 4px;
		margin-left: auto;
		margin-right: 10px;
	}
	
	.status-indicator {
		width: 8px;
		height: 8px;
		border-radius: 50%;
	}
	
	.status-text {
		font-size: 11px;
		text-transform: capitalize;
	}
</style>
