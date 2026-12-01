import { test, expect } from '@playwright/test';
import { featureSocket } from './featureSocket.js';

import {
	FULL_TRADE_MASK,
	FULL_VENUE_MASK,
	AGGREGATE_VENUES,
	PERP_INDICES
} from '../../packages/market-features/contract.js';

const start = Date.UTC(2026, 9, 1);
function historical(price = 100, minutes = 1000) {
	return {
		schema_version: 19,
		type: 'historical',
		data: Array.from({ length: minutes }, (_, i) => ({
			candle_open_time: start + i * 60_000,
			candle: {
				open: price + (i % 10),
				high: price + 12,
				low: price - 2,
				close: price + ((i + 2) % 10),
				volume: 10
			},
			perp_bands: {
				certified: FULL_VENUE_MASK,
				venues: AGGREGATE_VENUES.map((_, venue) =>
					PERP_INDICES.includes(venue)
						? {
								high: price + 12 + venue,
								low: price - 2,
								close: price + ((i + 2) % 10),
								volume: 5 + venue
							}
						: null
				)
			},
			trade_delta: {
				universe_mask: FULL_TRADE_MASK,
				coverage_mask: FULL_TRADE_MASK,
				finalized: true,
				perp: i % 3 ? 2 : -1,
				spot: 1,
				perp_volume: 10,
				spot_volume: 10,
				complete: true,
				trade_count: 100 + (i % 10) * 20
			},
			funding: {
				funding_rate: 0.0001 + (i % 10) * 0.00001,
				funding_venues: FULL_VENUE_MASK
			},
			open_interest: 100_000 + i,
			open_interest_ohlc: {
				open: 100_000 + i,
				high: 100_000 + i,
				low: 100_000 + i,
				close: 100_000 + i,
				venue_mask: FULL_VENUE_MASK,
				coverage_complete: true
			}
		}))
	};
}
async function setup(page, initialHistory = historical()) {
	const errors = [];
	page.on('pageerror', (error) => errors.push(error.message));
	const connections = [];
	await page.routeWebSocket('**:3001/ws?*', (transport) => {
		const socket = featureSocket(transport);
		connections.push(socket);
		socket.send(
			JSON.stringify({
				type: 'protocol',
				schema_version: 19,
				orderbook_schema: 1,
				symbol: new URL(socket.url()).searchParams.get('symbol')
			})
		);
		socket.send(JSON.stringify(initialHistory));
	});
	await page.goto('/');
	await expect(page.getByRole('button', { name: 'Connected', exact: true })).toBeVisible();
	await expect(page.getByText('Loading market data…')).toHaveCount(0);
	return { connections, errors };
}
test('five-minute Hurst trace appears after warmup and clears on another timeframe', async ({
	page
}) => {
	const { connections, errors } = await setup(page);
	const hasTrace = () =>
		page.locator('.chart-canvas').evaluate((canvas) => {
			const top = Math.round(canvas.height * 0.91);
			const pixels = canvas
				.getContext('2d')
				.getImageData(
					0,
					top,
					canvas.width - 80 * window.devicePixelRatio,
					canvas.height - top
				).data;
			for (let i = 0; i < pixels.length; i += 4) {
				const [r, g, b] = pixels.subarray(i, i + 3);
				if (r > 70 && r > g * 1.4 && g > b * 1.2 && b > r * 0.48) return true;
			}
			return false;
		});
	expect(await hasTrace()).toBe(false);
	connections[0].send(JSON.stringify(historical(100, 7500)));
	await expect.poll(hasTrace).toBe(true);
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '1m', exact: true }).click();
	await expect.poll(hasTrace).toBe(false);
	expect(errors).toEqual([]);
});

const image = (page) => page.locator('.chart-canvas').evaluate((canvas) => canvas.toDataURL());

test('tape speed sums trades within the selected candle and replaces live corrections', async ({
	page
}) => {
	await page.addInitScript(() => {
		window.tapeLabels = [];
		const fillRect = CanvasRenderingContext2D.prototype.fillRect;
		const fillText = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillRect = function (x, y, w, h) {
			if (
				x === 0 &&
				y === 0 &&
				w === this.canvas.width / window.devicePixelRatio &&
				h === this.canvas.height / window.devicePixelRatio &&
				h > 300
			)
				window.tapeLabels = [];
			return fillRect.call(this, x, y, w, h);
		};
		CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
			if (typeof text === 'string' && /^[0-9,]+$/.test(text)) window.tapeLabels.push(text);
			return fillText.call(this, text, ...args);
		};
	});
	const { connections, errors } = await setup(page);
	const payload = historical();
	for (const [i, row] of payload.data.entries()) {
		row.trade_delta.trade_count = i < 995 ? 0 : [10, 20, 30, 40, 90][i - 995];
	}
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => page.evaluate(() => window.tapeLabels.includes('190'))).toBe(true);
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '1m', exact: true }).click();
	await expect.poll(() => page.evaluate(() => window.tapeLabels.includes('90'))).toBe(true);
	await page.getByRole('button', { name: '1m', exact: true }).click();
	await page.getByRole('button', { name: '5m', exact: true }).click();
	connections[0].send(
		JSON.stringify({
			type: 'cvd',
			schema_version: 19,
			time: start + 999 * 60000,
			trade_delta: {
				universe_mask: FULL_TRADE_MASK,
				coverage_mask: FULL_TRADE_MASK,
				finalized: true,
				perp: 0,
				spot: 0,
				trade_count: 60,
				complete: true
			}
		})
	);
	await expect.poll(() => page.evaluate(() => window.tapeLabels.includes('160'))).toBe(true);
	const corrected = payload.data.at(-1);
	corrected.revisions = { candle: 1, trades: 10 };
	corrected.trade_delta.trade_count = 600;
	connections[0].send(
		JSON.stringify({ type: 'historical', schema_version: 19, data: [corrected] })
	);
	await expect.poll(() => page.evaluate(() => window.tapeLabels.includes('700'))).toBe(true);
	connections[0].send(
		JSON.stringify({
			type: 'cvd',
			schema_version: 19,
			revision: 9,
			time: corrected.candle_open_time,
			trade_delta: {
				universe_mask: FULL_TRADE_MASK,
				coverage_mask: FULL_TRADE_MASK,
				finalized: true,
				perp: 0,
				spot: 0,
				trade_count: 60,
				complete: false
			}
		})
	);
	connections[0].send(
		JSON.stringify({ type: 'historical', schema_version: 19, data: [corrected] })
	);
	await expect.poll(() => page.evaluate(() => window.tapeLabels.includes('700'))).toBe(true);

	expect(errors).toEqual([]);
});

test('OI increases and decreases are drawn on opposite sides of zero at both timeframes', async ({
	page
}) => {
	const { connections, errors } = await setup(page);
	const payload = historical();
	for (const [i, row] of payload.data.entries()) {
		const change = Math.floor(i / 5) % 2 === 0 ? 25 : -25;
		row.open_interest = 100000 + change;
		row.open_interest_ohlc = {
			open: 100000,
			high: 100025,
			low: 99975,
			close: row.open_interest,
			venue_mask: FULL_VENUE_MASK,
			coverage_complete: true
		};
	}
	connections[0].send(JSON.stringify(payload));
	const checkBodies = (topRatio) =>
		page.locator('.chart-canvas').evaluate((canvas, topRatio) => {
			const top = Math.round(canvas.height * topRatio);
			const mid = Math.round(canvas.height * (topRatio + 0.045));
			const ctx = canvas.getContext('2d');
			const count = (y) => {
				const pixels = ctx.getImageData(0, y, canvas.width - 100 * devicePixelRatio, 1).data;
				let green = 0,
					red = 0;
				for (let i = 0; i < pixels.length; i += 4) {
					if (pixels[i] === 0 && pixels[i + 1] === 204 && pixels[i + 2] === 0) green++;
					if (pixels[i] === 255 && pixels[i + 1] === 51 && pixels[i + 2] === 51) red++;
				}
				return [green > 0, red > 0];
			};
			const offset = Math.round((mid - top) / 2);
			return [count(mid - offset), count(mid + offset)];
		}, topRatio);
	await expect
		.poll(() => checkBodies(0.64))
		.toEqual([
			[true, false],
			[false, true]
		]);
	const settings = page.getByRole('button', { name: 'Chart settings', exact: true });
	const oiDisplay = page.getByRole('combobox', { name: 'Open Interest display' });
	const hurst = page.getByRole('button', { name: 'Hurst Exponent (5m)' });
	await settings.click();
	await oiDisplay.selectOption({ label: 'Line only' });
	await expect
		.poll(() => checkBodies(0.64))
		.toEqual([
			[false, false],
			[false, false]
		]);
	await hurst.click();
	await expect(hurst).toHaveAttribute('aria-pressed', 'false');
	await oiDisplay.selectOption({ label: 'Line + candle changes' });
	await expect
		.poll(() => checkBodies(0.73))
		.toEqual([
			[true, false],
			[false, true]
		]);
	await settings.click();
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '1m', exact: true }).click();
	await expect
		.poll(() => checkBodies(0.73))
		.toEqual([
			[true, false],
			[false, true]
		]);
	await page.getByRole('button', { name: '1m', exact: true }).click();
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await settings.click();
	await expect(hurst).toHaveAttribute('aria-pressed', 'false');
	await hurst.click();
	await expect
		.poll(() => checkBodies(0.64))
		.toEqual([
			[true, false],
			[false, true]
		]);
	expect(errors).toEqual([]);
});

test('compact header fixes candle style and fits the full session bar when resized', async ({
	page
}) => {
	const { errors } = await setup(page);
	const header = page.locator('.chart-header');
	await expect(page.locator('.flow-legend')).toHaveCount(0);
	await expect(
		page.getByRole('combobox', { name: 'Open interest background strategy' })
	).toHaveCount(0);
	const coin = page.getByRole('button', { name: 'Bitcoin market', exact: true });
	await expect(coin).toBeVisible();
	await expect(coin).toHaveText('');
	await expect(coin.locator('img')).toHaveAttribute('src', '/bitcoin-btc-logo.png');
	await expect(coin.locator('.dropdown-arrow')).toBeVisible();
	await expect(
		header.getByRole('button', { name: /Bloomberg|Price × OI|Regional Sessions/ })
	).toHaveCount(0);
	await coin.click();
	await page.getByRole('button', { name: /Bitcoin · BTC\/USDT Perp/ }).click();
	await expect(coin).toHaveText('');
	for (const width of [1280, 768, 375, 320]) {
		await page.setViewportSize({ width, height: 800 });
		await expect
			.poll(() =>
				header.evaluate((element) => {
					const canvas = element.querySelector('.time-bar-canvas');
					const bounds = canvas.getBoundingClientRect();
					const headerBounds = element.getBoundingClientRect();
					const connectionBounds = element
						.querySelector('.connection-button')
						.getBoundingClientRect();
					const controls = element.querySelectorAll('.header-button');
					const lastControl = controls[controls.length - 1].getBoundingClientRect();
					const ctx = canvas.getContext('2d');
					const white = (x) =>
						[...ctx.getImageData(x, 0, 1, 1).data].every((value) => value === 255);
					return (
						bounds.width > 0 &&
						element.scrollWidth <= element.clientWidth &&
						bounds.left >= lastControl.right &&
						bounds.right <= connectionBounds.left &&
						connectionBounds.right <= headerBounds.right &&
						bounds.top >= headerBounds.top &&
						bounds.bottom <= headerBounds.bottom &&
						canvas.width === Math.round(bounds.width * window.devicePixelRatio) &&
						white(0) &&
						white(canvas.width - 1)
					);
				})
			)
			.toBe(true);
		if (width === 1280 || width === 375) {
			await page.screenshot({ path: test.info().outputPath(`compact-header-${width}.png`) });
		}
	}
	expect(errors).toEqual([]);
});

test('funding stays green while the tape speed line stays orange over its shading', async ({
	page
}) => {
	await page.addInitScript(() => {
		window.paneLabels = [];
		const original = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, x, y, ...rest) {
			if (
				text.startsWith('Open Interest') ||
				text.startsWith('Tape Speed') ||
				['Funding Rate', 'Premium Index'].includes(text)
			)
				window.paneLabels.push({ text, y });
			return original.call(this, text, x, y, ...rest);
		};
	});
	const { connections, errors } = await setup(page);
	const pixels = await page.locator('.chart-canvas').evaluate((canvas) => {
		const dpr = window.devicePixelRatio;
		const priceHeight = Math.floor((canvas.height / dpr) * 0.64) * dpr;
		const paneHeight = Math.floor((canvas.height / dpr) * 0.09) * dpr;
		const ctx = canvas.getContext('2d');
		const countColors = (y, height) => {
			const pixels = ctx.getImageData(
				0,
				y + 2 * dpr,
				canvas.width - 80 * dpr,
				height - 4 * dpr
			).data;
			let white = 0;
			let red = 0;
			let cyan = 0;
			let green = 0;
			let orange = 0;
			for (let i = 0; i < pixels.length; i += 4) {
				const [r, g, b] = pixels.slice(i, i + 3);
				if (r > 100 && r === g && g === b) white++;
				if (g > 10 && g > r * 1.8 && b > r * 1.8) cyan++;
				if (g > 10 && g > r * 1.8 && g > b * 1.8) green++;
				if (r > 10 && r > g * 1.3 && g > b * 1.8) orange++;
				if (r > 10 && r > g * 1.8 && r > b * 1.8) red++;
			}
			return { white, red, cyan, green, orange };
		};
		return {
			middle: countColors(priceHeight + paneHeight, paneHeight),
			bottom: countColors(priceHeight + 2 * paneHeight, paneHeight)
		};
	});
	expect(pixels.middle.orange).toBeGreaterThan(0);
	expect(pixels.bottom.red).toBe(0);
	// Ignore isolated antialiased blue UI pixels; a shaded area produces many pixels.
	expect(pixels.bottom.cyan).toBeLessThan(5);
	expect(pixels.bottom.green).toBeGreaterThan(0);

	const labels = await page.evaluate(() => window.paneLabels);

	expect(new Set(labels.map(({ text }) => text))).toEqual(
		new Set(['Open Interest', 'Funding Rate', 'Tape Speed'])
	);
	expect(labels.find(({ text }) => text === 'Open Interest').y).toBeLessThan(
		labels.find(({ text }) => text === 'Tape Speed').y
	);
	expect(labels.find(({ text }) => text === 'Tape Speed').y).toBeLessThan(
		labels.find(({ text }) => text === 'Funding Rate').y
	);
	const before = await image(page);
	connections[0].send(
		JSON.stringify({
			type: 'funding',
			time: start + 999 * 60000,
			funding_rate: -0.0003,
			funding_venues: FULL_VENUE_MASK
		})
	);
	await expect.poll(() => image(page)).not.toBe(before);
	expect(errors).toEqual([]);
});

// Test real component wiring and canvas output with deterministic exchange messages.
test('history refresh, timeframe changes and old candle corrections redraw the chart', async ({
	page
}) => {
	const { connections, errors } = await setup(page);
	const initial = await image(page);
	connections[0].send(JSON.stringify(historical(200)));
	await expect.poll(() => image(page)).not.toBe(initial);
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '1m', exact: true }).click();
	const minuteImage = await image(page);
	await page.getByRole('button', { name: '1m', exact: true }).click();
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await expect.poll(() => image(page)).not.toBe(minuteImage);
	const before = await image(page);
	connections[0].send(
		JSON.stringify({
			type: 'candle',
			schema_version: 19,
			time: start + 900 * 60_000,
			open: 210,
			high: 500,
			low: 200,
			close: 220,
			volume: 10
		})
	);
	await expect.poll(() => image(page)).not.toBe(before);
	expect(errors).toEqual([]);
});

test('reconnect restores data and subsequent updates keep working', async ({ page }) => {
	const { connections, errors } = await setup(page);
	await connections[0].close();
	await expect.poll(() => connections.length).toBe(2);
	await expect(page.getByRole('button', { name: 'Connected', exact: true })).toBeVisible();
	const before = await image(page);
	connections[1].send(JSON.stringify(historical(500)));
	await expect.poll(() => image(page)).not.toBe(before);
	expect(errors).toEqual([]);
});

test('canvas tracks container changes and window resizing', async ({ page }) => {
	const { connections, errors } = await setup(page);
	const canvas = page.locator('.chart-canvas');
	const before = await canvas.evaluate((element) => element.height);
	connections[0].send(
		JSON.stringify({
			type: 'system',
			event: 'daily_backfill',
			status: 'starting',
			data: { day: 'yesterday' }
		})
	);
	await expect(page.getByText('Reconciling yesterday trades…')).toBeVisible();
	await expect.poll(() => canvas.evaluate((element) => element.height)).toBeLessThan(before);
	await page.setViewportSize({ width: 950, height: 620 });
	await expect
		.poll(() => canvas.evaluate((element) => element.width))
		.toBe(950 * (await page.evaluate(() => window.devicePixelRatio)));
	const sizes = await canvas.evaluate((element) => ({
		height: element.height,
		parent:
			Math.floor(element.parentElement.getBoundingClientRect().height) * window.devicePixelRatio
	}));
	expect(sizes.height).toBe(sizes.parent);
	expect(errors).toEqual([]);
});

test('pan, zoom, reset and crosshair render without market events', async ({ page }) => {
	const { errors } = await setup(page);
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await page.getByRole('button', { name: 'Crosshair' }).click();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	const overlay = page.locator('.overlay-canvas');
	const before = await image(page);
	await overlay.hover({ position: { x: 500, y: 300 } });
	await page.mouse.wheel(0, -600);
	await expect.poll(() => image(page)).not.toBe(before);
	const zoomed = await image(page);
	await page.mouse.down();
	await page.mouse.move(800, 330, { steps: 8 });
	await page.mouse.up();
	await expect.poll(() => image(page)).not.toBe(zoomed);
	await overlay.dblclick({ position: { x: 500, y: 300 } });
	const pixels = await overlay.evaluate((canvas) =>
		canvas
			.getContext('2d')
			.getImageData(0, 0, canvas.width, canvas.height)
			.data.some((value) => value !== 0)
	);
	expect(pixels).toBe(true);
	expect(errors).toEqual([]);
});

test('black axes, orange tape speed and deviation percentages render together', async ({
	page
}) => {
	const { connections, errors } = await setup(page);
	const payload = historical();
	for (const [i, row] of payload.data.entries()) {
		row.bands = {
			vwap: 105,
			inner_upper: 107,
			outer_upper: 110,
			inner_lower: 103,
			outer_lower: 100
		};
		row.trade_delta.trade_count = Math.round(200 + Math.sin(i / 30) * 100);
	}
	const before = await image(page);
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => image(page)).not.toBe(before);
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await page.getByRole('button', { name: 'Rolling Deviation Bands', exact: true }).click();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	const stats = await page.locator('.chart-canvas').evaluate((canvas) => {
		const dpr = window.devicePixelRatio;
		const width = canvas.width / dpr;
		const height = canvas.height / dpr;
		const ctx = canvas.getContext('2d');
		const tapeTop = Math.round(height * 0.73) + 2;
		const tapeBottom = Math.round(height * 0.82) - 2;
		const pixels = ctx.getImageData(
			0,
			tapeTop * dpr,
			(width - 80) * dpr,
			(tapeBottom - tapeTop) * dpr
		).data;
		let cyan = 0,
			red = 0,
			grayAxis = 0;
		for (let i = 0; i < pixels.length; i += 4) {
			if (pixels[i + 1] > 10 && pixels[i + 1] > pixels[i] * 1.8 && pixels[i + 2] > pixels[i] * 1.8)
				cyan++;
			if (pixels[i] > 10 && pixels[i] > pixels[i + 1] * 1.3 && pixels[i + 1] > pixels[i + 2] * 1.8)
				red++;
		}
		const axis = ctx.getImageData((width - 80) * dpr, 0, 80 * dpr, canvas.height).data;
		for (let i = 0; i < axis.length; i += 4) {
			if (axis[i] === 14 && axis[i + 1] === 16 && axis[i + 2] === 19) grayAxis++;
		}
		return { cyan, red, grayAxis };
	});

	expect(stats.red).toBeGreaterThan(0);
	expect(stats.grayAxis).toBe(0);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('bands-and-tape.png') });
});

test('OI and Tape Speed shade independently from their own scores', async ({ page }) => {
	const { connections, errors } = await setup(page);
	const payload = historical();
	let previous = 0;
	for (const [i, row] of payload.data.entries()) {
		const imbalance = Math.sin(i / 90) * 1000 + Math.sin(i / 11) * 60;
		row.trade_delta.perp = imbalance - previous;
		row.trade_delta.spot = 0;
		previous = imbalance;
		row.open_interest = 100000;
		row.open_interest_ohlc = {
			open: 100000,
			close: 100000,
			low: 100000,
			high: 100000,
			venue_mask: FULL_VENUE_MASK,
			coverage_complete: true
		};
	}
	const before = await image(page);
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => image(page)).not.toBe(before);
	const readBackdrop = (ratio) =>
		page.locator('.chart-canvas').evaluate((canvas, ratio) => {
			const dpr = window.devicePixelRatio;
			const paneTop = Math.round((canvas.height / dpr) * ratio);
			// Sample the top padding, clear of candles, trace and labels.
			const pixels = canvas
				.getContext('2d')
				.getImageData(0, (paneTop + 2) * dpr, canvas.width - 180 * dpr, 1).data;
			let red = 0,
				cyan = 0,
				dark = 0,
				peak = 0;
			for (let i = 0; i < pixels.length; i += 4) {
				const [r, g, b] = pixels.slice(i, i + 3);
				peak = Math.max(peak, r, g, b);
				if (r > 15 && r > g * 1.8) red++;
				if (g > 15 && g > r * 1.8 && b > r * 1.8) cyan++;
				if (Math.max(r, g, b) < 5) dark++;
			}
			return { red, cyan, dark, peak };
		}, ratio);
	const backdrop = await readBackdrop(0.73);
	expect(backdrop.red).toBeGreaterThan(0);
	expect(backdrop.cyan).toBeGreaterThan(0);
	expect(backdrop.dark).toBeGreaterThan(0);
	expect(backdrop.peak).toBeLessThanOrEqual(113);
	expect((await readBackdrop(0.64)).peak).toBe(0);
	for (const [i, row] of payload.data.entries()) {
		const level = 100000 + Math.sin(i / 90) * 1000;
		row.open_interest = level;
		row.open_interest_ohlc = {
			open: level,
			close: level,
			low: level,
			high: level,
			venue_mask: FULL_VENUE_MASK,
			coverage_complete: true
		};
	}
	connections[0].send(JSON.stringify(payload));
	await expect.poll(async () => (await readBackdrop(0.64)).cyan).toBeGreaterThan(0);
	expect((await readBackdrop(0.64)).red).toBeGreaterThan(0);
	expect(await readBackdrop(0.73)).toEqual(backdrop);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('cvd-reference-style.png') });
});

test('perpetual volume bands render independently of OI', async ({ page }) => {
	await page.addInitScript(() => {
		window.bandLabels = new Set();
		const fillText = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, x, y, ...args) {
			// Band guides draw two upper and two lower deviations on the price pane.
			if (y < this.canvas.height / window.devicePixelRatio / 2 && /^-?\d+\.\d{2}%$/.test(text))
				window.bandLabels.add(text);
			return fillText.call(this, text, x, y, ...args);
		};
	});
	const payload = historical();
	for (const row of payload.data) {
		delete row.open_interest;
		delete row.open_interest_ohlc;
		delete row.bands;
		delete row.band_moment;
	}
	const { errors } = await setup(page, payload);
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '15m', exact: true }).click();
	const deviations = () => page.evaluate(() => Array.from(window.bandLabels, parseFloat));
	expect(await deviations()).toEqual([]);
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await page.getByRole('button', { name: 'Rolling Deviation Bands', exact: true }).click();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await expect.poll(async () => (await deviations()).filter((n) => n > 0)).toHaveLength(2);
	await expect.poll(async () => (await deviations()).filter((n) => n < 0)).toHaveLength(2);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('rolling-bands.png') });
});

test('only rolling bands remain in settings, omit chart legends and survive timeframe changes', async ({
	page
}) => {
	await page.addInitScript(() => {
		window.bandLabels = [];
		const original = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
			if (
				typeof text === 'string' &&
				(text.startsWith('Rolling Deviation Bands') ||
					text.startsWith('Anchored VWAP') ||
					/^[AR] /.test(text))
			) {
				window.bandLabels.push(text);
				window.bandLabels = window.bandLabels.slice(-100);
			}
			return original.call(this, text, ...args);
		};
	});
	const { errors } = await setup(page);
	const settings = page.getByRole('button', { name: 'Chart settings', exact: true });
	const rolling = page.getByRole('button', { name: 'Rolling Deviation Bands', exact: true });
	const calendar = page.getByRole('button', { name: 'Deviation Bands', exact: true });
	await settings.click();
	await expect(rolling).toHaveAttribute('aria-pressed', 'false');
	await expect(calendar).toHaveCount(0);
	const before = await image(page);
	await rolling.click();
	await expect(rolling).toHaveAttribute('aria-pressed', 'true');
	await expect(calendar).toHaveCount(0);
	await expect.poll(() => image(page)).not.toBe(before);
	expect(await page.evaluate(() => window.bandLabels)).toEqual([]);
	await settings.click();
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '15m', exact: true }).click();
	expect(await page.evaluate(() => window.bandLabels)).toEqual([]);
	await settings.click();
	await expect(rolling).toHaveAttribute('aria-pressed', 'true');
	await rolling.click();
	await page.evaluate(() => {
		window.bandLabels = [];
	});
	await settings.click();
	expect(
		await page.evaluate(() =>
			window.bandLabels.some((t) => t.startsWith('Rolling Deviation Bands'))
		)
	).toBe(false);
	expect(errors).toEqual([]);
});

test('switches BTC and Ethena with isolated history, preserved timeframe and precise prices', async ({
	page
}) => {
	const connections = [];
	const errors = [];
	page.on('pageerror', (e) => errors.push(e.message));
	await page.addInitScript(() => {
		window.priceLabels = [];
		const fillText = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
			window.priceLabels.push(String(text));
			return fillText.call(this, text, ...args);
		};
	});
	await page.routeWebSocket('**:3001/ws?*', (transport) => {
		const socket = featureSocket(transport);
		connections.push(socket);
		const symbol = new URL(socket.url()).searchParams.get('symbol');
		socket.send(JSON.stringify({ type: 'protocol', schema_version: 19, symbol }));
		if (symbol === 'BTCUSDT') socket.send(JSON.stringify(historical(60000)));
	});
	await page.goto('/');
	await expect(page.getByText('Loading market data…')).toHaveCount(0);
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '15m', exact: true }).click();
	await page.getByRole('button', { name: 'Bitcoin market', exact: true }).click();
	await page.getByRole('button', { name: 'Ethena · ENA/USDT Perp', exact: true }).click();
	const enaLogo = page
		.getByRole('button', { name: 'Ethena market', exact: true })
		.getByRole('img', { name: 'ENA', exact: true });
	await expect(enaLogo).toHaveAttribute('src', '/ethena-ena-logo.svg');
	await expect
		.poll(() => enaLogo.evaluate((img) => img.complete && img.naturalWidth > 0))
		.toBe(true);
	await expect(page.getByText('Loading market data…')).toBeVisible();
	await expect(page.getByRole('button', { name: '15m', exact: true })).toBeVisible();
	const ena = historical();
	for (const row of ena.data)
		row.candle = { open: 0.1873, high: 0.1874, low: 0.1872, close: 0.18735, volume: 1000 };
	await page.evaluate(() => {
		window.priceLabels = [];
	});
	connections.at(-1).send(JSON.stringify(ena));
	await expect(page.getByText('Loading market data…')).toHaveCount(0);
	await expect.poll(() => page.evaluate(() => window.priceLabels.includes('0.18735'))).toBe(true);
	expect(
		await page.evaluate(() => window.priceLabels.some((label) => /60,0\d\d/.test(label)))
	).toBe(false);
	await page.screenshot({ path: test.info().outputPath('ethena-chart.png') });
	await page.getByRole('button', { name: 'Ethena market', exact: true }).click();
	await page.getByRole('button', { name: 'Bitcoin · BTC/USDT Perp', exact: true }).click();
	await expect(page.getByText('Loading market data…')).toHaveCount(0);
	expect(connections.map((socket) => new URL(socket.url()).searchParams.get('symbol'))).toEqual([
		'BTCUSDT',
		'ENAUSDT',
		'BTCUSDT'
	]);
	expect(errors).toEqual([]);
});

test('book panes render server values and switch display modes', async ({ page }) => {
	await page.addInitScript(() => {
		window.bookLabels = [];
		const original = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
			window.bookLabels.push(String(text));
			if (window.bookLabels.length > 5000) window.bookLabels.splice(0, 1000);
			return original.call(this, text, ...args);
		};
	});
	const { connections, errors } = await setup(page);
	await page.getByRole('button', { name: 'Chart settings' }).click();
	await page.getByRole('button', { name: 'Order book / order flow' }).click();
	const bar = (time) => ({
		time,
		obi: [25, null, -10, null],
		ofi: 10,
		normalized_ofi: 0.75,
		coverage: [1, 0, 1, 0],
		complete: true,
		provisional: false
	});
	connections[0].send(
		JSON.stringify({
			type: 'orderbook_features',
			schema_version: 19,
			schema: 1,
			symbol: 'BTCUSDT',
			venue: 'binance',
			market: 'perpetual',
			timeframe: '5m',
			subscription_id: 2,
			epoch: 'book-test',
			revision: 1,
			replace: true,
			retained_from_ms: 0,
			eligible: true,
			status: 'live',
			bars: Array.from({ length: 200 }, (_, i) => bar(start + i * 300000))
		})
	);
	await expect.poll(() => page.evaluate(() => window.bookLabels.includes('+0.750'))).toBe(true);
	await page.getByLabel('Order book depth band').selectOption('2');
	await expect
		.poll(() =>
			page.evaluate(() => window.bookLabels.some((s) => s === 'OBI · Binance perp · 5 bp'))
		)
		.toBe(true);
	await page.getByLabel('Depth-normalized OFI').uncheck();
	await expect.poll(() => page.evaluate(() => window.bookLabels.includes('+10.000'))).toBe(true);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('orderbook.png') });
});
