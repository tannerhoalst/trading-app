<script>
	import ChartComponent from '$lib/components/Chart.svelte';
	import * as Card from '$lib/components/ui/card/index.js';
	import { Button } from '$lib/components/ui/button/index.js';
</script>

<main class="w-screen h-screen p-4">
	<Card.Root>
		<Card.Header>
			<div class="flex justify-between items-center">
				<div>
					<Card.Title>Trading Chart</Card.Title>
					<Card.Description>Real-time price data</Card.Description>
				</div>
				<Button>Export</Button>
			</div>
		</Card.Header>
		<Card.Content class="pt-6">
			<ChartComponent />
		</Card.Content>
	</Card.Root>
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
