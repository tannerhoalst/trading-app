import { parseMarketMessage } from './protocol.js';

export class MarketDataClient {
	constructor({
		url,
		onMessage = () => {},
		onStatus = () => {},
		onError = () => {},
		shouldReconnect = () => true,
		reconnectDelayMs = 2000,
		WebSocketImpl = globalThis.WebSocket
	}) {
		Object.assign(this, {
			url,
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
		this.socket.onopen = () => {
			this.reconnectAttempts = 0;
			this.onStatus('connected', 0);
		};
		this.socket.onmessage = (event) => {
			try {
				this.onMessage(parseMarketMessage(event.data));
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
