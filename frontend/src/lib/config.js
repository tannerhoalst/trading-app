// WebSocket configuration
// Can be overridden via environment variables or localStorage

export function getWebSocketUrl() {
    // Check if we're in a browser environment
    if (typeof window !== 'undefined') {
        // Check localStorage first (for runtime switching)
        const savedUrl = localStorage.getItem('ws_url');
        if (savedUrl) {
            return savedUrl;
        }
    }
    
    // Check if we're in development or production
    if (import.meta.env.VITE_WS_URL) {
        return import.meta.env.VITE_WS_URL;
    }
    
    // Auto-detect based on current location
    if (typeof window !== 'undefined') {
        const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
        const host = window.location.hostname;
        
        // If accessing from localhost, connect to the Raspberry Pi
        if (host === 'localhost' || host === '127.0.0.1') {
            return 'ws://192.168.68.111:3001/ws';
        }
        
        // Otherwise, assume we're accessing the Pi directly
        return `${protocol}//${host}:3001/ws`;
    }
    
    // Default fallback (for SSR)
    return 'ws://192.168.68.111:3001/ws';
}

export function getApiUrl() {
    const wsUrl = getWebSocketUrl();
    return wsUrl.replace('ws://', 'http://').replace('wss://', 'https://').replace('/ws', '');
}

// Helper to switch between local and Pi
export function setDataSource(source) {
    switch(source) {
        case 'local':
            localStorage.setItem('ws_url', 'ws://127.0.0.1:3001/ws');
            break;
        case 'pi':
            // Try common Pi hostnames
            const piHost = prompt('Enter your Raspberry Pi address:', 'raspberrypi.local');
            if (piHost) {
                localStorage.setItem('ws_url', `ws://${piHost}:3001/ws`);
            }
            break;
        case 'custom':
            const customUrl = prompt('Enter WebSocket URL:', 'ws://192.168.1.100:3001/ws');
            if (customUrl) {
                localStorage.setItem('ws_url', customUrl);
            }
            break;
        default:
            localStorage.removeItem('ws_url');
    }
    
    // Reload to apply new connection
    window.location.reload();
}

// Export for use in dev tools console
if (typeof window !== 'undefined') {
    window.setDataSource = setDataSource;
    window.getCurrentDataSource = () => getWebSocketUrl();
}