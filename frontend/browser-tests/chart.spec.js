import { test, expect } from '@playwright/test';
import { featureSocket } from './featureSocket.js';

const start = Date.UTC(2026, 9, 1);
function historical(price = 100, minutes = 1000) {
	return {
		schema_version: 18,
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
			funding: {
				funding_rate: 0.0001 + (i % 10) * 0.00001,
				funding_venues: 15
			},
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
	await page.routeWebSocket('**:3001/ws?*', (transport) => {
		const socket = featureSocket(transport);
		connections.push(socket);
		socket.send(
			JSON.stringify({
				type: 'protocol',
				schema_version: 18,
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
			schema_version: 18,
			time: start + 999 * 60000,
			trade_delta: { perp: 0, spot: 0, trade_count: 60, complete: true }
		})
	);
	await expect.poll(() => page.evaluate(() => window.tapeLabels.includes('160'))).toBe(true);
	const corrected = payload.data.at(-1);
	corrected.revisions = { candle: 1, trades: 10 };
	corrected.trade_delta.trade_count = 600;
	connections[0].send(
		JSON.stringify({ type: 'historical', schema_version: 18, data: [corrected] })
	);
	await expect.poll(() => page.evaluate(() => window.tapeLabels.includes('700'))).toBe(true);
	connections[0].send(
		JSON.stringify({
			type: 'cvd',
			schema_version: 18,
			revision: 9,
			time: corrected.candle_open_time,
			trade_delta: { perp: 0, spot: 0, trade_count: 60, complete: false }
		})
	);
	connections[0].send(
		JSON.stringify({ type: 'historical', schema_version: 18, data: [corrected] })
	);
	await expect.poll(() => page.evaluate(() => window.tapeLabels.includes('700'))).toBe(true);

	expect(errors).toEqual([]);
});

test('open interest renders a thin white line without candle bodies on the selected timeframe', async ({
	page
}) => {
	await page.addInitScript(() => {
		window.oiBodies = [];
		window.oiLines = [];
		const fillRect = CanvasRenderingContext2D.prototype.fillRect;
		CanvasRenderingContext2D.prototype.fillRect = function (x, y, w, h) {
			const dpr = window.devicePixelRatio;
			const width = this.canvas.width / dpr;
			const height = this.canvas.height / dpr;
			if (x === 0 && y === 0 && w === width && h === height && height > 300) {
				window.oiBodies = [];
				window.oiLines = [];
			}
			const top = Math.floor(height * 0.73);
			const bottom = top + Math.floor(height * 0.09);
			if (
				height > 300 &&
				y >= top &&
				y + h <= bottom &&
				x > 0 &&
				x + w < width - 80 &&
				w < 100 &&
				h > 1
			)
				window.oiBodies.push(this.fillStyle);
			return fillRect.call(this, x, y, w, h);
		};
		const paths = new WeakMap();
		for (const method of ['beginPath', 'moveTo', 'lineTo']) {
			const original = CanvasRenderingContext2D.prototype[method];
			CanvasRenderingContext2D.prototype[method] = function (...args) {
				if (method === 'beginPath') paths.set(this, []);
				else paths.get(this)?.push(args);
				return original.apply(this, args);
			};
		}
		const stroke = CanvasRenderingContext2D.prototype.stroke;
		CanvasRenderingContext2D.prototype.stroke = function (...args) {
			const path = paths.get(this) ?? [];
			const dpr = window.devicePixelRatio;
			const width = this.canvas.width / dpr;
			const height = this.canvas.height / dpr;
			const top = Math.floor(height * 0.73);
			const bottom = top + Math.floor(height * 0.09);
			if (
				height > 300 &&
				path.length === 2 &&
				path.every(([x, y]) => x > 0 && x < width - 80 && y > top && y < bottom)
			) {
				window.oiLines.push({
					color: this.strokeStyle,
					physicalWidth: this.lineWidth * this.getTransform().a
				});
			}
			return stroke.apply(this, args);
		};
	});
	const { connections, errors } = await setup(page);
	const payload = historical();
	for (const [i, row] of payload.data.entries()) {
		const up = Math.floor(i / 5) % 2 === 0;
		row.open_interest = up ? 100100 : 100000;
		row.open_interest_ohlc = {
			open: up ? 100000 : 100100,
			high: 100150,
			low: 99950,
			close: row.open_interest,
			coverage_complete: true
		};
	}
	connections[0].send(JSON.stringify(payload));
	const assertLine = async () => {
		await expect.poll(() => page.evaluate(() => window.oiLines.length)).toBeGreaterThan(10);
		const rendered = await page.evaluate(() => ({
			lines: window.oiLines,
			bodies: window.oiBodies
		}));
		expect(rendered.bodies).toEqual([]);
		expect(
			rendered.lines.every((line) => line.color === '#ffffff' && line.physicalWidth === 1)
		).toBe(true);
	};
	await assertLine();
	await page.screenshot({ path: test.info().outputPath('open-interest-line.png') });
	await page.evaluate(() => {
		window.oiLines = [];
		window.oiBodies = [];
	});
	await page.getByRole('button', { name: '5m', exact: true }).click();
	await page.getByRole('button', { name: '1m', exact: true }).click();
	await assertLine();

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

test('funding stays green while the middle tape speed line is orange without shading', async ({
	page
}) => {
	await page.addInitScript(() => {
		window.paneLabels = [];
		const original = CanvasRenderingContext2D.prototype.fillText;
		CanvasRenderingContext2D.prototype.fillText = function (text, x, y, ...rest) {
			if (['Open Interest', 'Funding Rate', 'Premium Index', 'Tape Speed'].includes(text))
				window.paneLabels.push({ text, y });
			return original.call(this, text, x, y, ...rest);
		};
	});
	const { connections, errors } = await setup(page);
	const pixels = await page.locator('.chart-canvas').evaluate((canvas) => {
		const dpr = window.devicePixelRatio;
		const priceHeight = Math.floor((canvas.height / dpr) * 0.73) * dpr;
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
	expect(pixels.middle.cyan).toBeLessThan(5);
	const labels = await page.evaluate(() => window.paneLabels);
	for (const name of ['Open Interest', 'Funding Rate', 'Tape Speed'])
		expect(labels.some(({ text }) => text === name)).toBe(true);
	expect(labels.some(({ text }) => text === 'Premium Index')).toBe(false);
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
			funding_venues: 15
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
			schema_version: 18,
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
		const priceHeight = Math.floor(height * 0.73);
		const tapeTop = priceHeight + Math.floor(height * 0.09);
		const pixels = ctx.getImageData(
			0,
			tapeTop * dpr,
			(width - 80) * dpr,
			Math.floor(height * 0.09) * dpr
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
	expect(stats.cyan).toBeLessThan(5);
	expect(stats.red).toBeGreaterThan(0);
	expect(stats.grayAxis).toBe(0);
	expect(errors).toEqual([]);
	await page.screenshot({ path: test.info().outputPath('bands-and-tape.png') });
});

test('CVD background uses subdued red and cyan with near-black weak scores', async ({ page }) => {
	const { connections, errors } = await setup(page);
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
		// Sample above the OI candles' five-pixel padding and away from the axis/title.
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

test('rolling volume bands render from candles without OI or server band inputs', async ({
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
				if (pixels[i] === 85 && pixels[i + 1] === 85 && pixels[i + 2] === 85) count++;
			}
			return count;
		});
	const before = await countBandPixels();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await page.getByRole('button', { name: 'Rolling Deviation Bands', exact: true }).click();
	await page.getByRole('button', { name: 'Chart settings', exact: true }).click();
	await expect.poll(countBandPixels).toBeGreaterThan(before + 30);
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

test('sequential VWAPs follow wick extremes and confirm only when the outside group ends', async ({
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
	const payload = historical(100, 14000);
	for (const [i, row] of payload.data.entries()) {
		const center = Math.floor(i / 5) % 2 ? 106 : 94;
		row.candle = { open: center, high: center + 1, low: center - 1, close: center, volume: 10 };
		delete row.trade_delta;
	}
	connections[0].send(JSON.stringify({ ...payload, data: payload.data.slice(0, 1000) }));
	const settings = page.getByRole('button', { name: 'Chart settings', exact: true });
	await settings.click();
	await page.getByRole('button', { name: 'Rolling Deviation Bands', exact: true }).click();
	await settings.click();
	expect(
		await page.evaluate(() => window.vwapLabels.some((t) => String(t).startsWith('Anchored VWAP')))
	).toBe(false);
	expect(await page.evaluate(() => window.vwapCircles)).toHaveLength(0);
	const beforeFullHistory = await image(page);
	connections[0].send(JSON.stringify(payload));
	await expect.poll(() => image(page)).not.toBe(beforeFullHistory);
	for (const [color, prices, inside] of [
		['#d02030', { open: 100, high: 130, low: 99, close: 100, volume: 10 }, { high: 110 }],
		['#2596be', { open: 100, high: 101, low: 70, close: 100, volume: 10 }, { low: 90 }]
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
		// Closing inside the band does not remove an outside wick.
		const beforeCorrection = await image(page);
		for (const row of payload.data.slice(-5)) row.candle.close = color === '#d02030' ? 99 : 101;
		connections[0].send(JSON.stringify(payload));
		await expect.poll(() => image(page)).not.toBe(beforeCorrection);
		expect(
			await page.evaluate((color) => window.vwapCircles.filter((c) => c.color === color), color)
		).toHaveLength(1);
		for (const row of payload.data.slice(-5)) Object.assign(row.candle, inside);
		connections[0].send(JSON.stringify(payload));
		await expect
			.poll(() =>
				page.evaluate((color) => window.vwapCircles.filter((c) => c.color === color), color)
			)
			.toHaveLength(0);
	}
	for (const row of payload.data.slice(-5))
		row.candle = { open: 100, high: 101, low: 70, close: 100, volume: 10 };
	const append = (prices) => {
		for (let i = 0; i < 5; i++)
			payload.data.push({
				candle_open_time: start + payload.data.length * 60000,
				candle: { open: 100, high: 101, low: 99, close: 100, volume: 10, ...prices }
			});
	};
	append({ low: 75 });
	connections[0].send(JSON.stringify(payload));
	await expect
		.poll(() => page.evaluate(() => window.vwapCircles.filter((c) => c.color === '#2596be')))
		.toHaveLength(1);
	const previousCyanX = await page.evaluate(
		() => window.vwapCircles.find((c) => c.color === '#2596be').x
	);
	for (const row of payload.data.slice(-5)) row.candle.low = 65;
	connections[0].send(JSON.stringify(payload));
	await expect
		.poll(() => page.evaluate(() => window.vwapCircles.find((c) => c.color === '#2596be')?.x))
		.toBeGreaterThan(previousCyanX);
	expect(
		await page.evaluate(() => window.vwapCircles.filter((c) => c.color === '#2596be'))
	).toHaveLength(1);
	expect(
		await page.evaluate(() => window.vwapCircles.find((c) => c.color === '#2596be').filled)
	).toBe(false);
	append({});
	connections[0].send(JSON.stringify(payload));
	append({}); // The first inside candle is now closed.
	connections[0].send(JSON.stringify(payload));
	await expect
		.poll(() =>
			page.evaluate(() => window.vwapCircles.some((c) => c.color === '#2596be' && c.filled))
		)
		.toBe(true);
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
	await page.routeWebSocket('**:3001/ws?*', (transport) => {
		const socket = featureSocket(transport);
		connections.push(socket);
		const symbol = new URL(socket.url()).searchParams.get('symbol');
		socket.send(JSON.stringify({ type: 'protocol', schema_version: 18, symbol }));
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
