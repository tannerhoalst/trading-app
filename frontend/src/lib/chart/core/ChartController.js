import { MarketDataStore } from '../../market/MarketDataStore.js';
import { MarketDataClient } from '../../market/MarketDataClient.js';
import { openInterestProfileMessageToState } from '../../market/protocol.js';
import { getDefaultVisibleBars } from '../../market/timeframes.js';

/** Connects transport and canonical data to the chart; contains no Svelte state. */
export class ChartController {
	/**
	 * @param {{renderer: import('./ChartRenderer.js').ChartRenderer, url: string,
	 * onStatus?: (status: string, attempts: number) => void,
	 * onError?: (error: unknown) => void, onSystem?: (event: object) => void,
	 * onData?: () => void, WebSocketImpl?: typeof WebSocket}} options
	 */
	constructor({
		renderer,
		url,
		onStatus = () => {},
		onError = () => {},
		onSystem = () => {},
		onData = () => {},
		WebSocketImpl = globalThis.WebSocket
	}) {
		this.renderer = renderer;
		this.store = new MarketDataStore();
		this.client = new MarketDataClient({
			url,
			WebSocketImpl,
			onError,
			onStatus: (status, attempts) => {
				if (status === 'connecting') this.store.beginConnection();
				onStatus(status, attempts);
			},
			onMessage: (message) => {
				if (message.type === 'system') return onSystem(message);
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

	connect() {
		this.client.connect();
	}
	destroy() {
		this.client.disconnect();
	}
}
