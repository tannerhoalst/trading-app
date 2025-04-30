<script>
	import WebSocketDebug from '$lib/components/WebSocketDebug.svelte';
	import ChartComponent from '$lib/components/Chart.svelte';
</script>

<main class="w-screen h-screen">
	<!-- <WebSocketDebug />  -->
	<ChartComponent />
</main>

<style>
	:global(html),
	:global(body),
	:global(main) {
		margin: 0;
		padding: 0;
		width: 100%;
		height: 100%;
	}
	:global(canvas) {
		cursor: crosshair !important;
	}
</style>
