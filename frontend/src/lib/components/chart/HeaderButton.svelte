<script>
	import { onMount } from 'svelte';

	export let showMenu = false;
	export let onClick = () => {};
	export let label = undefined;
	export let alignMenu = 'right'; // 'left' or 'right'

	let container;

	onMount(() => {
		function closeMenuOnOutsidePointer(event) {
			if (showMenu && container && !container.contains(event.target)) {
				showMenu = false;
			}
		}

		document.addEventListener('pointerdown', closeMenuOnOutsidePointer, true);
		return () => document.removeEventListener('pointerdown', closeMenuOnOutsidePointer, true);
	});
</script>

<div class="relative" bind:this={container}>
	<button
		class="header-button"
		aria-label={label}
		aria-expanded={showMenu}
		on:click={() => {
			showMenu = !showMenu;
			onClick();
		}}
	>
		<slot name="content" />
		<svg class="dropdown-arrow" fill="none" stroke="currentColor" viewBox="0 0 24 24">
			<path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 9l-7 7-7-7" />
		</svg>
	</button>

	{#if showMenu}
		<div class="dropdown-menu" style={alignMenu === 'left' ? 'left: 0' : 'right: 0'}>
			<slot name="menu" />
		</div>
	{/if}
</div>

<style>
	.relative {
		position: relative;
		flex: 0 0 auto;
	}

	.header-button {
		display: flex;
		align-items: center;
		gap: 0.375rem;
		padding: 0.125rem 0.5rem;
		background-color: rgb(31, 41, 55);
		border: none;
		border-radius: 0.375rem;
		color: rgb(209, 213, 219);
		font-size: 12px;
		cursor: pointer;
		transition: background-color 0.15s;
		height: 20px;
		white-space: nowrap;
	}

	.header-button:hover {
		background-color: rgb(55, 65, 81);
	}

	.dropdown-arrow {
		width: 12px;
		height: 12px;
		color: rgb(156, 163, 175);
	}

	.dropdown-menu {
		position: absolute;
		top: calc(100% + 8px);
		min-width: 200px;
		background-color: rgb(31, 41, 55);
		background: rgb(31, 41, 55);
		border-radius: 0.5rem;
		box-shadow: 0 10px 25px rgba(0, 0, 0, 0.5);
		z-index: 1000;
		border: 1px solid rgb(55, 65, 81);
		overflow: visible;
		opacity: 1;
	}
</style>
