<script>
	import ChartComponent from '#lib/components/chart/Chart.svelte';
</script>

<main class="h-screen w-screen">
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
