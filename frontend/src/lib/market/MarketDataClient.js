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
		inactivityTimeoutMs = 15000,
		WebSocketImpl = globalThis.WebSocket,
		setTimeoutImpl = globalThis.setTimeout.bind(globalThis),
		clearTimeoutImpl = globalThis.clearTimeout.bind(globalThis)
	}) {
		Object.assign(this, {
			url,
			expectedSymbol,
			onMessage,
			onStatus,
			onError,
			shouldReconnect,
			reconnectDelayMs,
			inactivityTimeoutMs,
			WebSocketImpl,
			setTimeoutImpl,
			clearTimeoutImpl
		});
		// Each state owns its socket or retry timer. Its identity also rejects callbacks
		// that were already queued when that connection was replaced or stopped.
		this.state = { phase: 'idle' };
		this.reconnectAttempts = 0;
	}

	get socket() {
		return this.state.socket ?? null;
	}

	get reconnectTimer() {
		return this.state.timer ?? null;
	}

	connect() {
		this.disconnect(false);
		const connection = { phase: 'connecting', socket: null, identified: !this.expectedSymbol };
		this.state = connection;
		this.onStatus('connecting', this.reconnectAttempts);
		if (this.state !== connection) return;
		try {
			connection.socket = new this.WebSocketImpl(this.url);
		} catch (error) {
			this.reportError(error, connection);
			if (this.state === connection) {
				this.state = { phase: 'idle' };
				this.scheduleReconnect();
			}
			return;
		}
		const socket = connection.socket;
		socket.onopen = () => {
			if (this.state !== connection) return;
			connection.phase = 'connected';
			this.armInactivity(connection);
			this.reconnectAttempts = 0;
			this.onStatus('connected', 0);
		};
		socket.onmessage = (event) => {
			if (this.state !== connection) return;
			try {
				const message = parseMarketMessage(event.data);
				if (this.expectedSymbol && message.type === 'protocol') {
					if (message.symbol !== this.expectedSymbol) {
						this.disconnect();
						this.reportError(
							new Error(`Expected ${this.expectedSymbol}, received ${message.symbol}`),
							this.state
						);
						return;
					}
					connection.identified = true;
				}
				if (
					this.expectedSymbol &&
					message.type.startsWith('feature_') &&
					message.symbol &&
					message.symbol !== this.expectedSymbol
				)
					throw new Error('Feature publication belongs to another market');
				if (!connection.identified)
					throw new Error('Market data arrived before its market identity');
				this.onMessage(message);
				if (
					this.state === connection &&
					(message.type === 'feature_snapshot' || message.type === 'feature_delta')
				)
					this.armInactivity(connection);
			} catch (error) {
				this.reportError(error, connection);
				if (this.state === connection) {
					this.disconnect(false);
					this.scheduleReconnect();
				}
			}
		};
		socket.onerror = (error) => this.reportError(error, connection);
		socket.onclose = () => {
			if (this.state !== connection) return;
			if (connection.inactivityTimer !== undefined)
				this.clearTimeoutImpl(connection.inactivityTimer);
			this.detach(socket);
			const disconnected = { phase: 'idle' };
			this.state = disconnected;
			this.onStatus('disconnected', this.reconnectAttempts);
			if (this.state === disconnected) this.scheduleReconnect();
		};
	}

	armInactivity(connection) {
		if (connection.inactivityTimer !== undefined) this.clearTimeoutImpl(connection.inactivityTimer);
		const generation = Symbol();
		connection.inactivityGeneration = generation;
		connection.inactivityTimer = this.setTimeoutImpl(() => {
			if (this.state !== connection || connection.inactivityGeneration !== generation) return;
			this.reportError(new Error('Market feature stream stalled'), connection);
			if (this.state !== connection) return;
			this.disconnect(false);
			this.scheduleReconnect();
		}, this.inactivityTimeoutMs);
	}

	send(message) {
		if (this.state.phase === 'connected') this.socket.send(JSON.stringify(message));
	}

	reportError(error, owner) {
		if (this.state !== owner) return;
		this.onError(error);
		if (this.state === owner) this.onStatus('error', this.reconnectAttempts);
	}

	scheduleReconnect() {
		const previous = this.state;
		if (previous.phase !== 'idle' || !this.shouldReconnect() || this.state !== previous) return;
		const waiting = { phase: 'retry_wait', timer: null };
		this.state = waiting;
		this.reconnectAttempts += 1;
		waiting.timer = this.setTimeoutImpl(() => {
			if (this.state !== waiting) return;
			this.connect();
		}, this.reconnectDelayMs);
	}

	detach(socket) {
		socket.onopen = null;
		socket.onmessage = null;
		socket.onerror = null;
		socket.onclose = null;
	}

	disconnect(permanent = true) {
		const previous = this.state;
		this.state = { phase: permanent ? 'stopped' : 'idle' };
		if (previous.inactivityTimer !== undefined) this.clearTimeoutImpl(previous.inactivityTimer);
		if (previous.phase === 'retry_wait') this.clearTimeoutImpl(previous.timer);
		if (previous.socket) {
			this.detach(previous.socket);
			previous.socket.close();
		}
	}
}
