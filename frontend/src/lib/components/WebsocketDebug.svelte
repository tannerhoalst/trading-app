<script>
	import { onMount, onDestroy } from 'svelte';
	import { getWebSocketUrl } from '$lib/config.js';

	let socket;
	let lastLoggedTime = null;

	onMount(() => {
		console.log('Viewport CSS Width:', window.innerWidth);
		console.log('Viewport CSS Height:', window.innerHeight);
		console.log('Device Pixel Ratio:', window.devicePixelRatio);
		const wsUrl = getWebSocketUrl();
		console.log('Connecting to:', wsUrl);
		socket = new WebSocket(wsUrl);

		socket.onmessage = (event) => {
			try {
				const data = JSON.parse(event.data);

				// Only log if current_time has changed
				if (data.total_data.current_time !== lastLoggedTime) {
					lastLoggedTime = data.total_data.current_time;
					console.log(JSON.stringify(data, null, 2));
				}
			} catch (error) {
				console.error('Error parsing WebSocket data:', error);
			}
		};

		socket.onerror = (e) => console.error('WebSocket error:', e);
		socket.onclose = () => console.log('WebSocket connection closed');
	});

	onDestroy(() => {
		if (socket) {
			socket.close();
			console.log('WebSocket manually closed on destroy');		
		}
	});
</script>

<main class="w-screen h-screen flex items-center justify-center">
	<h1 class="text-xl font-bold">Open console to debug websocket</h1>
</main>

<style>
	:global(html),
	:global(body),
	:global(main) {
		margin: 0;
		padding: 0;
		width: 100%;
		height: 100%;
		font-family: sans-serif;
		background-color: #f4f4f4;
	}
</style>
