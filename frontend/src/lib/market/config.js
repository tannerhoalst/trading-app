function configuredWebSocketUrl() {
	if (typeof import.meta !== 'undefined' && import.meta.env?.VITE_WS_URL) {
		return import.meta.env.VITE_WS_URL;
	}

	if (typeof window !== 'undefined') {
		const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
		const port = import.meta.env?.VITE_WS_PORT || '3001';
		return `${protocol}//${window.location.hostname}:${port}/ws`;
	}

	return 'ws://127.0.0.1:3001/ws';
}

export function getWebSocketUrl() {
	return configuredWebSocketUrl();
}

export function getApiUrl() {
	const apiUrl = new URL(getWebSocketUrl());
	apiUrl.protocol = apiUrl.protocol === 'wss:' ? 'https:' : 'http:';
	apiUrl.pathname = '';
	return apiUrl.toString().replace(/\/$/, '');
}
