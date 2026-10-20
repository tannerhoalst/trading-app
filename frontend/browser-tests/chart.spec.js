import { test, expect } from '@playwright/test';

const start = Date.UTC(2026, 9, 1);
function historical(price = 100, minutes = 1000) {
	return {
		schema_version: 14,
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
			trade_delta: {
				perp: i % 3 ? 2 : -1,
				spot: 1,
				perp_volume: 10,
				spot_volume: 10,
				complete: true,
				trade_count: 100 + (i % 10) * 20
			},
			derivatives: { funding_rate: 0.0001 + (i % 10) * 0.00001, funding_venues: 15 },
			open_interest: 100_000 + i,
			open_interest_ohlc: {
				open: 100_000 + i,
				high: 100_000 + i,
				low: 100_000 + i,
				close: 100_000 + i,
				coverage_complete: true
			}
		}))
	};
}
async function setup(page) {
	const errors = [];
	page.on('pageerror', (error) => errors.push(error.message));
	const connections = [];
	await page.routeWebSocket('**:3001/ws?*', (socket) => {
		connections.push(socket);
		socket.send(
			JSON.stringify({
				type: 'protocol',
				schema_version: 14,
				symbol: new URL(socket.url()).searchParams.get('symbol')
			})
		);
		socket.send(JSON.stringify(historical()));
	});
	await page.goto('/');
	await expect(page.getByRole('button', { name: 'Connected', exact: true })).toBeVisible();
	await expect(page.getByText('Loading market data…')).toHaveCount(0);
	return { connections, errors };
}
const image = (page) => page.locator('.chart-canvas').evaluate((canvas) => canvas.toDataURL());

test('flow background defaults to exhaustion and can be compared with original CVD', async ({
	page
}) => {
	const { errors } = await setup(page);
	const strategy = page.getByRole('combobox', { name: 'Open interest background strategy' });
	await expect(strategy).toHaveValue('exhaustion');
	await expect(page.getByText('Cyan: oversold setup')).toBeVisible();
	const exhaustion = await image(page);
	await strategy.selectOption('original');
	await expect(page.getByText('1,440-candle cumulative perp − spot range')).toBeVisible();
	await expect.poll(() => image(page)).not.toBe(exhaustion);
	await strategy.selectOption('exhaustion');
	await expect(page.getByText('▲ / ▼ confirmed turns')).toBeVisible();
	await expect.poll(() => image(page)).toBe(exhaustion);
	await page.setViewportSize({ width: 375, height: 800 });
	await expect(strategy).toBeVisible();
	expect(await page.locator('.flow-legend').evaluate((e) => e.scrollWidth <= e.clientWidth)).toBe(
		true
	);
	expect(errors).toEqual([]);
});

test('compact header fixes candle style and fits the full session bar when resized', async ({
	page
}) => {
	const { errors } = await setup(page);
	const header = page.locator('.chart-header');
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

test('white tape and funding traces retain the signed funding fill', async ({ page }) => {
	const { errors } = await setup(page);
	const pixels = await page.locator('.chart-canvas').evaluate((canvas) => {
		const dpr = window.devicePixelRatio;
		const priceHeight = Math.floor((canvas.height / dpr) * 0.73) * dpr;
		const paneHeight = Math.floor((canvas.height / dpr) * 0.09) * dpr;
		const ctx = canvas.getContext('2d');
		const countColors = (y, height) => {
			const pixels = ctx.getImageData(0, y, canvas.width - 80 * dpr, height).data;
			let white = 0;
			let cyan = 0;
			for (let i = 0; i < pixels.length; i += 4) {
				const [r, g, b] = pixels.slice(i, i + 3);
				if (r > 100 && r === g && g === b) white++;
				if (g > 10 && g > r * 1.8 && b > r * 1.8) cyan++;
			}
			return { white, cyan };
		};
		return {
			middle: countColors(priceHeight + paneHeight, paneHeight),
			bottom: countColors(priceHeight + 2 * paneHeight, paneHeight)
		};
	});
	expect(pixels.middle.white).toBeGreaterThan(0);
	expect(pixels.middle.cyan).toBe(0);
	expect(pixels.bottom.cyan).toBeGreaterThan(0);
	expect(pixels.bottom.white).toBeGreaterThan(0);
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
			schema_version: 14,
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

test('black axes, signed funding fill and deviation percentages render together', async ({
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
		row.derivatives.funding_rate = Math.sin(i / 30) * 0.0001;
	}
	const before = await image(page);
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => image(page)).not.toBe(before);
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await page.getByRole('button', { name: 'Deviation Bands', exact: true }).click();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	const stats = await page.locator('.chart-canvas').evaluate((canvas) => {
		const dpr = window.devicePixelRatio;
		const width = canvas.width / dpr;
		const height = canvas.height / dpr;
		const ctx = canvas.getContext('2d');
		const priceHeight = Math.floor(height * 0.73);
		const fundingTop = priceHeight + 2 * Math.floor(height * 0.09);
		const pixels = ctx.getImageData(
			0,
			fundingTop * dpr,
			(width - 80) * dpr,
			canvas.height - fundingTop * dpr
		).data;
		let cyan = 0,
			red = 0,
			grayAxis = 0;
		for (let i = 0; i < pixels.length; i += 4) {
			if (pixels[i + 1] > 10 && pixels[i + 1] > pixels[i] * 1.8 && pixels[i + 2] > pixels[i] * 1.8)
				cyan++;
			if (pixels[i] > 10 && pixels[i] > pixels[i + 1] * 1.8 && pixels[i] > pixels[i + 2] * 1.8)
				red++;
		}
		const axis = ctx.getImageData((width - 80) * dpr, 0, 80 * dpr, canvas.height).data;
		for (let i = 0; i < axis.length; i += 4) {
			if (axis[i] === 14 && axis[i + 1] === 16 && axis[i + 2] === 19) grayAxis++;
		}
		return { cyan, red, grayAxis };
	});
	expect(stats.cyan).toBeGreaterThan(0);
	expect(stats.red).toBeGreaterThan(0);
	expect(stats.grayAxis).toBe(0);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('bands-and-funding.png') });
});

test('CVD background uses subdued red and cyan with near-black weak scores', async ({ page }) => {
	const { connections, errors } = await setup(page);
	await page
		.getByRole('combobox', { name: 'Open interest background strategy' })
		.selectOption('original');
	const payload = historical();
	let previous = 0;
	for (const [i, row] of payload.data.entries()) {
		const imbalance = Math.sin(i / 90) * 1000 + Math.sin(i / 11) * 60;
		row.trade_delta.perp = imbalance - previous;
		row.trade_delta.spot = 0;
		previous = imbalance;
	}
	const before = await image(page);
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => image(page)).not.toBe(before);
	const backdrop = await page.locator('.chart-canvas').evaluate((canvas) => {
		const dpr = window.devicePixelRatio;
		const priceHeight = Math.floor((canvas.height / dpr) * 0.73);
		// Sample above the OI trace's five-pixel padding and away from the axis/title.
		const pixels = canvas
			.getContext('2d')
			.getImageData(0, (priceHeight + 2) * dpr, canvas.width - 180 * dpr, 1).data;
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
	});
	expect(backdrop.red).toBeGreaterThan(0);
	expect(backdrop.cyan).toBeGreaterThan(0);
	expect(backdrop.dark).toBeGreaterThan(0);
	expect(backdrop.peak).toBeLessThanOrEqual(113);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('cvd-reference-style.png') });
});

test('monthly volume bands render from candles without OI or server band inputs', async ({
	page
}) => {
	const { connections, errors } = await setup(page);
	const payload = historical();
	for (const row of payload.data) {
		delete row.open_interest;
		delete row.open_interest_ohlc;
		delete row.bands;
		delete row.band_moment;
	}
	connections[0].send(JSON.stringify(payload));
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '15m', exact: true }).click();
	const countBandPixels = () =>
		page.locator('.chart-canvas').evaluate((canvas) => {
			const dpr = window.devicePixelRatio;
			const pixels = canvas
				.getContext('2d')
				.getImageData(0, 0, canvas.width - 90 * dpr, Math.floor(canvas.height * 0.7)).data;
			let count = 0;
			for (let i = 0; i < pixels.length; i += 4) {
				if (pixels[i] === 51 && pixels[i + 1] === 51 && pixels[i + 2] === 51) count++;
			}
			return count;
		});
	const before = await countBandPixels();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await page.getByRole('button', { name: 'Deviation Bands', exact: true }).click();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await expect.poll(countBandPixels).toBeGreaterThan(before + 30);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('monthly-bands.png') });
});

test('anchored VWAP previews follow live CVD records without buy or sell labels', async ({
	page
}) => {
	await page.addInitScript(() => {
		window.signalLabels = [];
		const original = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
			if (typeof text === 'string' && text.includes('LIVE')) {
				window.signalLabels.push(text);
				window.signalLabels = window.signalLabels.slice(-100);
			}
			return original.call(this, text, ...args);
		};
	});
	const { connections, errors } = await setup(page);
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await page.getByRole('button', { name: 'Deviation Bands', exact: true }).click();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	const payload = historical();
	for (const row of payload.data) {
		row.trade_delta.perp = 0;
		row.trade_delta.spot = 0;
	}
	for (const row of payload.data.slice(-5)) row.trade_delta.perp = 10;
	await page.evaluate(() => {
		window.signalLabels = [];
	});
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => page.evaluate(() => window.signalLabels)).toContain('CVD HIGH · LIVE');
	// Same prices and volume: only the underlying flow changes direction.
	for (const row of payload.data.slice(-5)) row.trade_delta.perp = -10;
	await page.evaluate(() => {
		window.signalLabels = [];
	});
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => page.evaluate(() => window.signalLabels)).toContain('CVD LOW · LIVE');
	expect(
		await page.evaluate(() => window.signalLabels.some((label) => /BUY|SELL/.test(label)))
	).toBe(false);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('live-cvd-vwap.png') });
});

test('rolling bands toggle independently, show warmup counts and survive timeframe changes', async ({
	page
}) => {
	await page.addInitScript(() => {
		window.bandLabels = [];
		const original = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
			if (
				typeof text === 'string' &&
				(text.startsWith('Rolling Deviation Bands') || /^[AR] /.test(text))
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
	await expect(calendar).toHaveAttribute('aria-pressed', 'false');
	const before = await image(page);
	await rolling.click();
	await expect(rolling).toHaveAttribute('aria-pressed', 'true');
	await expect(calendar).toHaveAttribute('aria-pressed', 'false');
	await expect.poll(() => image(page)).not.toBe(before);
	await expect
		.poll(() => page.evaluate(() => window.bandLabels))
		.toContain('Rolling Deviation Bands · 200/1,440 candles');
	await calendar.click();
	await expect(calendar).toHaveAttribute('aria-pressed', 'true');
	await settings.click();
	await expect
		.poll(() =>
			page.evaluate(
				() =>
					window.bandLabels.some((t) => t.startsWith('A ')) &&
					window.bandLabels.some((t) => t.startsWith('R '))
			)
		)
		.toBe(true);
	await page.screenshot({ path: test.info().outputPath('rolling-comparison.png') });
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '15m', exact: true }).click();
	await expect
		.poll(() => page.evaluate(() => window.bandLabels))
		.toContain('Rolling Deviation Bands · 67/1,440 candles');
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

test('sequential VWAPs show one live restart circle per color and confirm it at candle close', async ({
	page
}) => {
	await page.addInitScript(() => {
		window.vwapLabels = [];
		window.vwapCircles = [];
		const fillText = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
			window.vwapLabels.push(text);
			return fillText.call(this, text, ...args);
		};
		const arc = CanvasRenderingContext2D.prototype.arc;
		CanvasRenderingContext2D.prototype.arc = function (x, y, r, ...args) {
			if (r === 3 && ['#d02030', '#2596be'].includes(this.strokeStyle))
				window.vwapCircles.push({ x, y, color: this.strokeStyle, filled: false });
			return arc.call(this, x, y, r, ...args);
		};
		const fill = CanvasRenderingContext2D.prototype.fill;
		CanvasRenderingContext2D.prototype.fill = function (...args) {
			const last = window.vwapCircles.at(-1);
			if (last && last.color === this.fillStyle) last.filled = true;
			return fill.apply(this, args);
		};
		const fillRect = CanvasRenderingContext2D.prototype.fillRect;
		CanvasRenderingContext2D.prototype.fillRect = function (x, y, w, h) {
			if (x === 0 && y === 0 && w > 500 && h > 400) {
				window.vwapLabels = [];
				window.vwapCircles = [];
			}
			return fillRect.call(this, x, y, w, h);
		};
	});
	const { connections, errors } = await setup(page);
	const payload = historical(100, 8000);
	for (const [i, row] of payload.data.entries()) {
		row.candle = {
			open: 100,
			high: Math.floor(i / 5) % 2 ? 108 : 112,
			low: 90,
			close: 100,
			volume: 10
		};
		delete row.trade_delta;
	}
	connections[0].send(JSON.stringify({ ...payload, data: payload.data.slice(0, 1000) }));
	const settings = page.getByRole('button', { name: 'Chart settings', exact: true });
	await settings.click();
	await page.getByRole('button', { name: 'Rolling Deviation Bands', exact: true }).click();
	await page.getByRole('button', { name: 'Deviation Bands', exact: true }).click();
	await settings.click();
	await expect
		.poll(() => page.evaluate(() => window.vwapLabels))
		.toContain('Anchored VWAP · warming up 200/1,440 candles');
	expect(await page.evaluate(() => window.vwapCircles)).toHaveLength(0);
	connections[0].send(JSON.stringify(payload));
	await expect
		.poll(() => page.evaluate(() => window.vwapLabels))
		.toContain('Anchored VWAP · percentage extremes');
	for (const [color, prices, withdrawClose] of [
		['#d02030', { open: 100, high: 112, low: 90, close: 111, volume: 10 }, 99],
		['#2596be', { open: 100, high: 110, low: 88, close: 89, volume: 10 }, 101]
	]) {
		for (const row of payload.data.slice(-5)) row.candle = { ...prices };
		connections[0].send(JSON.stringify(payload));
		await expect
			.poll(() =>
				page.evaluate((color) => window.vwapCircles.filter((c) => c.color === color), color)
			)
			.toHaveLength(1);
		expect(
			await page.evaluate(
				(color) => window.vwapCircles.find((c) => c.color === color).filled,
				color
			)
		).toBe(false);
		for (const row of payload.data.slice(-5)) row.candle.close = withdrawClose;
		connections[0].send(JSON.stringify(payload));
		await expect
			.poll(() =>
				page.evaluate((color) => window.vwapCircles.filter((c) => c.color === color).length, color)
			)
			.toBe(0);
	}
	// A deep open that rebounds by the close must not create a cyan anchor.
	const beforeOpenOnly = await image(page);
	for (const row of payload.data.slice(-5))
		row.candle = { open: 80, high: 110, low: 70, close: 101, volume: 10 };
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => image(page)).not.toBe(beforeOpenOnly);
	await expect
		.poll(() => page.evaluate(() => window.vwapCircles.filter((c) => c.color === '#2596be').length))
		.toBe(0);
	for (const row of payload.data.slice(-5))
		row.candle = { open: 100, high: 110, low: 88, close: 89, volume: 10 };
	payload.data.push({
		candle_open_time: start + 8000 * 60000,
		candle: { open: 100, high: 110, low: 90, close: 100, volume: 10 }
	});
	connections[0].send(JSON.stringify(payload));
	await expect
		.poll(() =>
			page.evaluate(() => window.vwapCircles.some((c) => c.color === '#2596be' && c.filled))
		)
		.toBe(true);
	// A more negative deviation on the adjacent candle replaces the group's earlier cyan circle.
	const previousCyanX = await page.evaluate(
		() => window.vwapCircles.find((c) => c.color === '#2596be').x
	);
	payload.data.at(-1).candle = { open: 100, high: 110, low: 84, close: 85, volume: 10 };
	connections[0].send(JSON.stringify(payload));
	await expect
		.poll(() => page.evaluate(() => window.vwapCircles.filter((c) => c.color === '#2596be')))
		.toHaveLength(1);
	await expect
		.poll(() => page.evaluate(() => window.vwapCircles.find((c) => c.color === '#2596be')?.x))
		.toBeGreaterThan(previousCyanX);
	expect(
		await page.evaluate(() => window.vwapCircles.find((c) => c.color === '#2596be').filled)
	).toBe(false);
	expect(
		await page.evaluate(() => window.vwapLabels.some((t) => /SETUP|Historical VWAP/.test(t)))
	).toBe(false);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('sequential-vwap-circles.png') });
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
	await page.routeWebSocket('**:3001/ws?*', (socket) => {
		connections.push(socket);
		const symbol = new URL(socket.url()).searchParams.get('symbol');
		socket.send(JSON.stringify({ type: 'protocol', schema_version: 14, symbol }));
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
