import { OrderBookStore } from '../../market/OrderBookStore.js';
import { MarketDataStore } from '../../market/MarketDataStore.js';
import { MarketDataClient } from '../../market/MarketDataClient.js';
import { openInterestProfileMessageToState } from '../../market/protocol.js';
import { getDefaultVisibleBars } from '../../market/timeframes.js';

/** Connects transport and canonical data to the chart; contains no Svelte state. */
export class ChartController {
	/**
	 * @param {{renderer: import('./ChartRenderer.js').ChartRenderer, url: string, symbol?: string,
	 * onStatus?: (status: string, attempts: number) => void,
	 * onError?: (error: unknown) => void, onSystem?: (event: object) => void,
	 * onData?: () => void, onProtocol?: (message: object) => void, WebSocketImpl?: typeof WebSocket}} options
	 */
	constructor({
		renderer,
		url,
		symbol,
		onStatus = () => {},
		onError = () => {},
		onSystem = () => {},
		onData = () => {},
		onProtocol = () => {},
		WebSocketImpl = globalThis.WebSocket
	}) {
		this.renderer = renderer;
		this.book = new OrderBookStore();
		this.bookBand = 0;
		this.bookNormalized = true;
		this.bookTimer = null;
		this.store = new MarketDataStore();
		this.client = new MarketDataClient({
			url,
			expectedSymbol: symbol,
			WebSocketImpl,
			onError,
			onStatus: (status, attempts) => {
				if (status === 'connecting') this.store.beginConnection();
				if (status !== 'connected' && this.store.orderBookEnabled) {
					this.book.status = `book stream ${status}`;
					this.renderer.setOrderBook?.(this.book, this.bookBand, this.bookNormalized);
				}
				onStatus(status, attempts);
			},
			onMessage: (message) => {
				if (message.type === 'orderbook_features') {
					clearTimeout(this.bookTimer);
					this.bookTimer = setTimeout(() => {
						this.book.status = 'book publication stalled';
						this.renderer.setOrderBook(this.book, this.bookBand, this.bookNormalized);
					}, 3000);
					if (
						this.book.apply(
							message,
							this.store.timeframe,
							this.store.subscriptionId,
							this.client.expectedSymbol
						)
					)
						this.renderer.setOrderBook(this.book, this.bookBand, this.bookNormalized);
					return;
				}
				if (message.type === 'system') return onSystem(message);
				if (message.type === 'protocol') {
					this.store.orderBookSupported = message.orderbook_schema === 1;
					this.store.compactOverlays = message.compact_feature_overlays === true;
					if (this.store.orderBookEnabled && !this.store.orderBookSupported) {
						this.book.status = 'restart backend to enable book features';
						this.renderer.setOrderBook(this.book, this.bookBand, this.bookNormalized);
					}
					this.client.send(this.store.subscription);
					return onProtocol(message);
				}
				if (message.type === 'feature_status') {
					if (message.subscription_id === this.store.subscriptionId) onStatus('waiting', 0);
					return;
				}
				if (message.type === 'open_interest_profile') {
					const profile = openInterestProfileMessageToState(message);
					this.renderer.setOpenInterestProfile(profile);
					return;
				}
				const change = this.store.applyMessage(message);
				if (change) {
					this.apply(change);
					onStatus(
						message.decision?.eligibility?.reasons?.includes('stale_market_data')
							? 'stale'
							: 'connected',
						0
					);
					onData();
				}
			}
		});
	}

	apply(change) {
		if (change.overlaysChanged) this.renderer.setFeatureOverlays(change.usSessionRanges);
		if (change.kind === 'replace') this.renderer.addData(change.bars);
		else if (change.bars.length || change.removed.length)
			this.renderer.patchData(change.bars, change.removed, change.overlaysChanged);
		else if (change.overlaysChanged) this.renderer.render();
	}

	setTimeframe(timeframe) {
		this.renderer.clearData();
		this.store.setTimeframe(timeframe);
		this.renderer.setTimeframe(timeframe);
		this.resetBook();
		this.client.send(this.store.subscription);
		this.renderer.setVisibleBars(getDefaultVisibleBars(timeframe));
	}

	setMarket(url, symbol, priceDecimals) {
		this.client.disconnect();
		const timeframe = this.store.timeframe;
		const bookEnabled = this.store.orderBookEnabled;
		this.store = new MarketDataStore();
		this.store.orderBookEnabled = bookEnabled;
		this.store.setTimeframe(timeframe);
		this.resetBook();
		this.renderer.resetMarket(priceDecimals);
		this.renderer.setVisibleBars(getDefaultVisibleBars(timeframe));
		this.client.url = url;
		this.client.expectedSymbol = symbol;
		this.client.reconnectAttempts = 0;
		this.client.connect();
	}

	resetBook() {
		clearTimeout(this.bookTimer);
		this.book = new OrderBookStore();
		this.renderer.setOrderBook?.(this.book, this.bookBand, this.bookNormalized);
	}
	setOrderBook(enabled, band = 0, normalized = true) {
		const changed = this.store.orderBookEnabled !== enabled;
		this.store.orderBookEnabled = enabled;
		if (enabled && !this.store.orderBookSupported)
			this.book.status = 'restart backend to enable book features';
		this.bookBand = band;
		this.bookNormalized = normalized;
		this.renderer.setOrderBookEnabled(enabled);
		this.renderer.setOrderBook(this.book, band, normalized);
		if (changed) {
			this.store.beginConnection();
			this.client.send(this.store.subscription);
		}
	}

	connect() {
		this.client.connect();
	}
	destroy() {
		clearTimeout(this.bookTimer);
		this.client.disconnect();
	}
}
