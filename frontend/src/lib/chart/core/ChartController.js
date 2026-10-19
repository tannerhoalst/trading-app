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
		this.store = new MarketDataStore();
		this.client = new MarketDataClient({
			url,
			expectedSymbol: symbol,
			WebSocketImpl,
			onError,
			onStatus: (status, attempts) => {
				if (status === 'connecting') this.store.beginConnection();
				onStatus(status, attempts);
			},
			onMessage: (message) => {
				if (message.type === 'system') return onSystem(message);
				if (message.type === 'protocol') return onProtocol(message);
				if (message.type === 'open_interest_profile') {
					const profile = openInterestProfileMessageToState(message);
					this.renderer.setOpenInterestProfile(profile);
					const change = this.store.setBandSessionAnchor(profile?.sessionStart);
					if (change) this.apply(change);
					return;
				}
				const change = this.store.applyMessage(message);
				if (change) {
					this.apply(change);
					onData();
				}
			}
		});
	}

	apply(change) {
		if (change.kind === 'replace') this.renderer.addData(change.bars);
		else for (const bar of change.bars) this.renderer.updateCandle(bar);
	}

	setTimeframe(timeframe) {
		this.renderer.clearData();
		this.apply(this.store.setTimeframe(timeframe));
		this.renderer.setVisibleBars(getDefaultVisibleBars(timeframe));
	}

	setMarket(url, symbol, priceDecimals) {
		this.client.disconnect();
		const timeframe = this.store.timeframe;
		this.store = new MarketDataStore();
		this.store.setTimeframe(timeframe);
		this.renderer.resetMarket(priceDecimals);
		this.renderer.setVisibleBars(getDefaultVisibleBars(timeframe));
		this.client.url = url;
		this.client.expectedSymbol = symbol;
		this.client.reconnectAttempts = 0;
		this.client.connect();
	}

	connect() {
		this.client.connect();
	}
	destroy() {
		this.client.disconnect();
	}
}
