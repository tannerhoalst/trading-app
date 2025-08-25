<script>
	import { getWebSocketUrl } from '$lib/config.js';
	
	export let status = 'disconnected';
	export let reconnectAttempts = 0;
	export let maxReconnectAttempts = 5;
	
	$: statusColor = {
		connected: 'bg-green-500',
		connecting: 'bg-yellow-500',
		disconnected: 'bg-red-500',
		reconnecting: 'bg-orange-500'
	}[status] || 'bg-gray-500';
	
	$: statusText = {
		connected: 'Connected',
		connecting: 'Connecting...',
		disconnected: 'Disconnected',
		reconnecting: `Reconnecting (${reconnectAttempts}/${maxReconnectAttempts})`
	}[status] || 'Unknown';
	
	let showMenu = false;
	$: currentSource = getWebSocketUrl();
</script>

<div class="relative">
	<button
		class="flex items-center gap-1.5 px-2 py-0.5 rounded-md bg-gray-800 hover:bg-gray-700 transition-colors text-xs"
		on:click={() => showMenu = !showMenu}
	>
		<div class="relative">
			<div class="w-2 h-2 rounded-full {statusColor}"></div>
			{#if status === 'connected'}
				<div class="absolute inset-0 w-2 h-2 rounded-full {statusColor} animate-ping"></div>
			{/if}
		</div>
		<span class="text-xs text-gray-300">{statusText}</span>
		<svg class="w-3 h-3 text-gray-400" fill="none" stroke="currentColor" viewBox="0 0 24 24">
			<path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 9l-7 7-7-7" />
		</svg>
	</button>
	
	{#if showMenu}
		<div class="absolute top-full right-0 mt-2 w-64 bg-gray-800 rounded-lg shadow-lg z-50 border border-gray-700">
			<div class="p-3">
				<div class="flex items-center gap-2 mb-3">
					<img src="/binance-logo.png" alt="Binance" class="w-5 h-5" />
					<span class="text-sm text-gray-200 font-medium">Binance</span>
				</div>
				<p class="text-xs text-gray-400 mb-1">Current Source:</p>
				<p class="text-sm text-gray-200 font-mono truncate">{currentSource}</p>
			</div>
		</div>
	{/if}
</div>

<style>
	@keyframes ping {
		75%, 100% {
			transform: scale(2);
			opacity: 0;
		}
	}
	
	.animate-ping {
		animation: ping 1s cubic-bezier(0, 0, 0.2, 1) infinite;
	}
</style>