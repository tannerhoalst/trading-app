const WS_URL = (() => {
    if (typeof import.meta !== 'undefined' && import.meta.env?.VITE_WS_URL) {
        return import.meta.env.VITE_WS_URL;
    }
    if (typeof import.meta !== 'undefined' && import.meta.env?.VITE_WS_PI_URL) {
        return import.meta.env.VITE_WS_PI_URL;
    }
    return 'ws://192.168.68.101:3001/ws';
})();

export function getWebSocketUrl() {
    return WS_URL;
}

export function getApiUrl() {
    return WS_URL
        .replace('ws://', 'http://')
        .replace('wss://', 'https://')
        .replace('/ws', '');
}
