<script>
	import { getWebSocketUrl } from '$lib/market/config.js';

	export let symbol = 'BTCUSDT';
	export let status = 'disconnected';
	export let reconnectAttempts = 0;
	export let maxReconnectAttempts = Number.POSITIVE_INFINITY;

	$: attemptsLabel = maxReconnectAttempts === Number.POSITIVE_INFINITY ? '∞' : maxReconnectAttempts;

	$: statusColor =
		{
			connected: 'bg-green-500',
			stale: 'bg-yellow-500',
			waiting: 'bg-yellow-500',
			connecting: 'bg-yellow-500',
			disconnected: 'bg-red-500',
			reconnecting: 'bg-orange-500',
			maintenance: 'bg-blue-500',
			error: 'bg-red-600'
		}[status] || 'bg-gray-500';

	$: statusText =
		{
			connected: 'Connected',
			stale: 'Market data delayed',
			waiting: 'Waiting for features',
			connecting: 'Connecting...',
			disconnected: 'Disconnected',
			reconnecting: `Reconnecting (${reconnectAttempts}/${attemptsLabel})`,
			maintenance: 'Maintenance',
			error: 'Error'
		}[status] || 'Unknown';

	let showMenu = false;
	$: currentSource = getWebSocketUrl(symbol);
</script>

<div class="relative">
	<button
		class="flex items-center gap-1.5 rounded-md bg-gray-800 px-2 py-0.5 text-xs transition-colors hover:bg-gray-700"
		on:click={() => (showMenu = !showMenu)}
	>
		<div class="relative">
			<div class="h-2 w-2 rounded-full {statusColor}"></div>
			{#if status === 'connected'}
				<div class="absolute inset-0 h-2 w-2 rounded-full {statusColor} animate-ping"></div>
			{/if}
		</div>
		<span class="text-xs text-gray-300">{statusText}</span>
		<svg class="h-3 w-3 text-gray-400" fill="none" stroke="currentColor" viewBox="0 0 24 24">
			<path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 9l-7 7-7-7" />
		</svg>
	</button>

	{#if showMenu}
		<div
			class="absolute top-full right-0 z-50 mt-2 w-64 rounded-lg border border-gray-700 bg-gray-800 shadow-lg"
		>
			<div class="p-3">
				<div class="mb-3 flex items-center gap-2">
					<span class="text-sm text-gray-200">{symbol}</span>
					<span class="text-sm font-medium text-gray-200">Aggregate market data</span>
				</div>
				<p class="mb-2 text-xs text-gray-400">
					Binance · Bybit · OKX · Hyperliquid · Coinbase (spot only) · Kraken
				</p>
				<p class="mb-1 text-xs text-gray-400">Current Source:</p>
				<p class="truncate font-mono text-sm text-gray-200">{currentSource}</p>
			</div>
		</div>
	{/if}
</div>

<style>
	@keyframes ping {
		75%,
		100% {
			transform: scale(2);
			opacity: 0;
		}
	}

	.animate-ping {
		animation: ping 1s cubic-bezier(0, 0, 0.2, 1) infinite;
	}
</style>
