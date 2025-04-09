<script>
	import { onMount, onDestroy } from 'svelte';

	let socket;

	onMount(() => {
		socket = new WebSocket('ws://127.0.0.1:3001/ws');

		socket.onmessage = (event) => {
			try {
				const data = JSON.parse(event.data);
				console.log('Full Data:', data);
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
