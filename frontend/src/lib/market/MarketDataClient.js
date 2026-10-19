import { parseMarketMessage } from './protocol.js';

export class MarketDataClient {
	constructor({
		url,
		expectedSymbol = null,
		onMessage = () => {},
		onStatus = () => {},
		onError = () => {},
		shouldReconnect = () => true,
		reconnectDelayMs = 2000,
		WebSocketImpl = globalThis.WebSocket
	}) {
		Object.assign(this, {
			url,
			expectedSymbol,
			onMessage,
			onStatus,
			onError,
			shouldReconnect,
			reconnectDelayMs,
			WebSocketImpl
		});
		this.socket = null;
		this.reconnectTimer = null;
		this.closedByClient = false;
		this.reconnectAttempts = 0;
	}

	connect() {
		this.disconnect(false);
		this.closedByClient = false;
		this.onStatus('connecting', this.reconnectAttempts);
		try {
			this.socket = new this.WebSocketImpl(this.url);
		} catch (error) {
			this.onError(error);
			this.onStatus('error', this.reconnectAttempts);
			this.scheduleReconnect();
			return;
		}
		const socket = this.socket;
		let identified = !this.expectedSymbol;
		this.socket.onopen = () => {
			if (this.socket !== socket) return;
			this.reconnectAttempts = 0;
			this.onStatus('connected', 0);
		};
		this.socket.onmessage = (event) => {
			if (this.socket !== socket) return;
			try {
				const message = parseMarketMessage(event.data);
				if (this.expectedSymbol && message.type === 'protocol') {
					if (message.symbol !== this.expectedSymbol) {
						this.disconnect();
						throw new Error(`Expected ${this.expectedSymbol}, received ${message.symbol}`);
					}
					identified = true;
				}
				if (!identified) throw new Error('Market data arrived before its market identity');
				this.onMessage(message);
			} catch (error) {
				this.onError(error);
				this.onStatus('error', this.reconnectAttempts);
			}
		};
		this.socket.onerror = (error) => {
			this.onError(error);
			this.onStatus('error', this.reconnectAttempts);
		};
		this.socket.onclose = () => {
			this.socket = null;
			this.onStatus('disconnected', this.reconnectAttempts);
			this.scheduleReconnect();
		};
	}

	scheduleReconnect() {
		if (this.closedByClient || !this.shouldReconnect() || this.reconnectTimer) return;
		this.reconnectAttempts += 1;
		this.reconnectTimer = setTimeout(() => {
			this.reconnectTimer = null;
			this.connect();
		}, this.reconnectDelayMs);
	}

	disconnect(permanent = true) {
		this.closedByClient = permanent;
		if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
		this.reconnectTimer = null;
		if (this.socket) {
			const socket = this.socket;
			socket.onopen = null;
			socket.onmessage = null;
			socket.onerror = null;
			socket.onclose = null;
			socket.close();
		}
		this.socket = null;
	}
}
