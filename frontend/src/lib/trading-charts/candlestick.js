/**
 * Candlestick.js
 *
 * Professional candlestick renderer with TradingView-like features:
 * - Multiple rendering styles (solid, hollow, bars, line)
 * - Pixel-perfect rendering with sub-pixel alignment
 * - Dynamic wick optimization based on zoom level
 * - Performance optimizations and viewport culling support
 */

export class Candlestick {
	/**
	 * @param {Object} options - Styling options for candlesticks
	 */
	constructor(options = {}) {
		// Rendering style: 'candles', 'hollow', 'bars', 'line'
		this.style = options.style || 'candles';

		// Colors
		this.colors = {
			upBody: options.upColor || '#26a69a', // TradingView-style green
			downBody: options.downColor || '#ef5350', // TradingView-style red
			upWick: options.wickUpColor || '#26a69a',
			downWick: options.wickDownColor || '#ef5350',
			upBorder: options.borderUpColor || '#26a69a',
			downBorder: options.borderDownColor || '#ef5350'
		};

		// Rendering options
		this.minBodyHeight = 1; // Minimum body height in pixels
		this.hollowBodies = options.hollowBodies || false; // Hollow green candles
		this.borderWidth = options.borderWidth || 1;

		// Performance options
		this.enableAntiAliasing = options.enableAntiAliasing !== false;
		this.pixelPerfect = options.pixelPerfect !== false;

		// Cache for performance
		this._lastDpr = null;
		this._wickWidthCache = new Map();
	}

	/**
	 * Align a rectangle horizontally to the device pixel grid
	 * @param {number} center - Desired center X in CSS pixels
	 * @param {number} width - Desired width in CSS pixels
	 * @param {number} dpr - Device pixel ratio
	 * @param {number} [minPhysicalPx=1] - Minimum width in physical pixels
	 * @returns {{left:number,width:number,center:number}}
	 */
	alignRect(center, width, dpr, minPhysicalPx = 1) {
		const minCssWidth = minPhysicalPx / dpr;
		const targetWidth = Math.max(width, minCssWidth);
		const widthDevice = Math.max(minPhysicalPx, Math.round(targetWidth * dpr));
		const alignedWidth = widthDevice / dpr;
		const leftDevice = Math.round((center - alignedWidth / 2) * dpr);
		const left = leftDevice / dpr;
		const alignedCenter = left + alignedWidth / 2;
		return { left, width: alignedWidth, center: alignedCenter };
	}

	/**
	 * Get optimal wick width based on bar width and DPR
	 */
	getWickWidth(barWidth, dpr) {
		const cacheKey = `${barWidth}_${dpr}`;

		if (this._wickWidthCache.has(cacheKey)) {
			return this._wickWidthCache.get(cacheKey);
		}

		let wickWidth;

		// Dynamic wick width based on bar width (like TradingView)
		if (barWidth >= 4) {
			// For wider bars, use 1 physical pixel
			wickWidth = 1 / dpr;
		} else if (barWidth >= 2) {
			// For medium bars, use slightly thinner
			wickWidth = Math.max(0.5 / dpr, 1 / dpr);
		} else {
			// For very thin bars, match bar width (becomes a line)
			wickWidth = barWidth;
		}

		this._wickWidthCache.set(cacheKey, wickWidth);
		return wickWidth;
	}

	/**
	 * Render a single candlestick with professional styling
	 */
	render(ctx, x, candle, yMapper, barWidth) {
		const { open, high, low, close } = candle;

		// Skip invalid candles
		if (!open || !high || !low || !close) return;

		// Get DPR from context
		const dpr = ctx.getTransform().a || 1;

		// Choose rendering method based on style
		switch (this.style) {
			case 'hollow':
				this.renderHollowCandle(ctx, x, candle, yMapper, barWidth, dpr);
				break;
			case 'bars':
				this.renderOHLCBar(ctx, x, candle, yMapper, barWidth, dpr);
				break;
			case 'line':
				this.renderLine(ctx, x, candle, yMapper);
				break;
			case 'candles':
			default:
				this.renderSolidCandle(ctx, x, candle, yMapper, barWidth, dpr);
				break;
		}
	}

	/**
	 * Render solid candlestick (default TradingView style)
	 */
	renderSolidCandle(ctx, x, candle, yMapper, barWidth, dpr) {
		const { open, high, low, close } = candle;
		const isUp = close >= open;

		// Map prices to pixel coordinates
		let openY = yMapper(open);
		let closeY = yMapper(close);
		let highY = yMapper(high);
		let lowY = yMapper(low);

		// Pixel-perfect alignment
		if (this.pixelPerfect) {
			openY = Math.round(openY);
			closeY = Math.round(closeY);
			highY = Math.round(highY);
			lowY = Math.round(lowY);
			x = Math.round(x);
		}

		// Calculate body dimensions
		const bodyTop = Math.min(openY, closeY);
		const bodyBottom = Math.max(openY, closeY);
		let bodyHeight = bodyBottom - bodyTop;

		// Ensure minimum body height for visibility
		if (bodyHeight < this.minBodyHeight) {
			bodyHeight = this.minBodyHeight;
			// Center the body if it's been expanded
			const center = (openY + closeY) / 2;
			const halfHeight = bodyHeight / 2;
			openY = center - halfHeight;
			closeY = center + halfHeight;
		}

		// Calculate body position and width (align to device pixels)
		const bodyWidth = Math.max(1, barWidth * 0.8); // 80% of available width
		const alignedBody = this.alignRect(x, bodyWidth, dpr);
		const bodyLeft = alignedBody.left;
		const bodyAlignedWidth = alignedBody.width;
		x = alignedBody.center;

		// Draw wicks first (behind body)
		const wickWidth = this.getWickWidth(barWidth, dpr);
		const alignedWick = this.alignRect(x, wickWidth, dpr);
		const wickX = alignedWick.left;
		const wickAlignedWidth = alignedWick.width;

		ctx.fillStyle = isUp ? this.colors.upWick : this.colors.downWick;

		// Upper wick
		if (highY < bodyTop) {
			ctx.fillRect(wickX, highY, wickAlignedWidth, bodyTop - highY);
		}

		// Lower wick
		if (lowY > bodyBottom) {
			ctx.fillRect(wickX, bodyBottom, wickAlignedWidth, lowY - bodyBottom);
		}

		// Draw body
		ctx.fillStyle = isUp ? this.colors.upBody : this.colors.downBody;
		ctx.fillRect(bodyLeft, bodyTop, bodyAlignedWidth, bodyHeight);
	}

	/**
	 * Render hollow candlestick (hollow for up, filled for down)
	 */
	renderHollowCandle(ctx, x, candle, yMapper, barWidth, dpr) {
		const { open, high, low, close } = candle;
		const isUp = close >= open;

		// Map prices to pixel coordinates
		let openY = yMapper(open);
		let closeY = yMapper(close);
		let highY = yMapper(high);
		let lowY = yMapper(low);

		// Pixel-perfect alignment
		if (this.pixelPerfect) {
			openY = Math.round(openY);
			closeY = Math.round(closeY);
			highY = Math.round(highY);
			lowY = Math.round(lowY);
			x = Math.round(x);
		}

		// Calculate body dimensions
		const bodyTop = Math.min(openY, closeY);
		const bodyBottom = Math.max(openY, closeY);
		let bodyHeight = bodyBottom - bodyTop;

		// Ensure minimum body height
		if (bodyHeight < this.minBodyHeight) {
			bodyHeight = this.minBodyHeight;
		}

		// Calculate body position and width (align to device pixels)
		const bodyWidth = Math.max(1, barWidth * 0.8);
		const alignedBody = this.alignRect(x, bodyWidth, dpr);
		const bodyLeft = alignedBody.left;
		const bodyAlignedWidth = alignedBody.width;
		x = alignedBody.center;

		// Draw wicks
		const wickWidth = this.getWickWidth(barWidth, dpr);
		const alignedWick = this.alignRect(x, wickWidth, dpr);
		const wickX = alignedWick.left;
		const wickAlignedWidth = alignedWick.width;

		ctx.fillStyle = isUp ? this.colors.upWick : this.colors.downWick;

		// Upper wick
		if (highY < bodyTop) {
			ctx.fillRect(wickX, highY, wickAlignedWidth, bodyTop - highY);
		}

		// Lower wick
		if (lowY > bodyBottom) {
			ctx.fillRect(wickX, bodyBottom, wickAlignedWidth, lowY - bodyBottom);
		}

		// Draw body - hollow for up, filled for down
		if (isUp) {
			// Hollow body for up candles
			ctx.strokeStyle = this.colors.upBorder;
			ctx.lineWidth = this.borderWidth / dpr;
			ctx.strokeRect(bodyLeft, bodyTop, bodyAlignedWidth, bodyHeight);
		} else {
			// Filled body for down candles
			ctx.fillStyle = this.colors.downBody;
			ctx.fillRect(bodyLeft, bodyTop, bodyAlignedWidth, bodyHeight);
		}
	}

	/**
	 * Render OHLC bar (traditional bar chart style)
	 */
	renderOHLCBar(ctx, x, candle, yMapper, barWidth, dpr) {
		const { open, high, low, close } = candle;
		const isUp = close >= open;

		// Map prices to pixel coordinates
		let openY = yMapper(open);
		let closeY = yMapper(close);
		let highY = yMapper(high);
		let lowY = yMapper(low);

		// Pixel-perfect alignment
		if (this.pixelPerfect) {
			openY = Math.round(openY);
			closeY = Math.round(closeY);
			highY = Math.round(highY);
			lowY = Math.round(lowY);
			x = Math.round(x);
		}

		const lineWidth = Math.max(1 / dpr, barWidth * 0.1);
		const tickWidth = Math.max(barWidth * 0.3, 2);

		ctx.strokeStyle = isUp ? this.colors.upBody : this.colors.downBody;
		ctx.lineWidth = lineWidth;

		// Vertical line from high to low
		ctx.beginPath();
		ctx.moveTo(x, highY);
		ctx.lineTo(x, lowY);
		ctx.stroke();

		// Left tick for open
		ctx.beginPath();
		ctx.moveTo(x - tickWidth, openY);
		ctx.lineTo(x, openY);
		ctx.stroke();

		// Right tick for close
		ctx.beginPath();
		ctx.moveTo(x, closeY);
		ctx.lineTo(x + tickWidth, closeY);
		ctx.stroke();
	}

	/**
	 * Render line chart (connects close prices)
	 */
	renderLine(ctx, x, candle, yMapper) {
		// Line rendering is typically handled at the Chart level
		// This is here for completeness but usually not called per-candle
		const closeY = this.pixelPerfect ? Math.round(yMapper(candle.close)) : yMapper(candle.close);

		// Return the point for line connection
		return { x: this.pixelPerfect ? Math.round(x) : x, y: closeY };
	}

	/**
	 * Batch render multiple candles with viewport culling
	 */
	renderBatch(ctx, candles, timeScale, yMapper, visibleRange) {
		// Only render candles within the visible range
		const visibleCandles = this.cullInvisibleCandles(candles, visibleRange);

		// Get bar width from TimeScale
		const barWidth = timeScale.getBarWidth();
		const dpr = ctx.getTransform().a || 1;

		// For line chart, collect points first
		if (this.style === 'line') {
			this.renderLineChart(ctx, visibleCandles, timeScale, yMapper, dpr);
			return;
		}

		// Render each visible candle
		for (const candle of visibleCandles) {
			const x = timeScale.timeToX(candle.time);
			if (x !== null) {
				this.render(ctx, x, candle, yMapper, barWidth);
			}
		}
	}

	/**
	 * Render line chart connecting close prices
	 */
	renderLineChart(ctx, candles, timeScale, yMapper, dpr) {
		if (candles.length === 0) return;

		ctx.strokeStyle = this.colors.upBody;
		ctx.lineWidth = Math.max(1 / dpr, 1);
		ctx.beginPath();

		let firstPoint = true;

		for (const candle of candles) {
			const x = timeScale.timeToX(candle.time);
			if (x === null) continue;

			const y = this.pixelPerfect ? Math.round(yMapper(candle.close)) : yMapper(candle.close);

			if (firstPoint) {
				ctx.moveTo(x, y);
				firstPoint = false;
			} else {
				ctx.lineTo(x, y);
			}
		}

		ctx.stroke();
	}

	/**
	 * Cull candles outside the visible range for performance
	 */
	cullInvisibleCandles(candles, visibleRange) {
		if (!visibleRange) return candles;

		const { startTime, endTime } = visibleRange;

		return candles.filter((candle) => {
			return candle.time >= startTime && candle.time <= endTime;
		});
	}

	/**
	 * Clear cache (call when zoom changes significantly)
	 */
	clearCache() {
		this._wickWidthCache.clear();
	}

	/**
	 * Set rendering style
	 */
	setStyle(style) {
		if (['candles', 'hollow', 'bars', 'line'].includes(style)) {
			this.style = style;
			this.clearCache();
		}
	}

	/**
	 * Update colors
	 */
	setColors(colors) {
		Object.assign(this.colors, colors);
	}
}
