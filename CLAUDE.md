# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

This is a high-frequency trading application with a multi-language architecture:

- **Frontend**: SvelteKit application with custom trading chart components and real-time data visualization
- **Backend**: Rust-based WebSocket server handling Binance data streams and client connections
- **Python Backend**: Auxiliary Python services for candlestick calculations and trade filtering

## Architecture

### Data Flow
The system follows a real-time data pipeline:
1. Rust backend connects to Binance WebSocket streams
2. Data is processed and stored in shared memory buffers
3. Frontend clients connect via WebSocket to receive live updates
4. Custom chart components render trading data with technical indicators

### Core Components
- `backend/src/websocket/binance.rs`: Binance API integration and data streaming
- `backend/src/websocket/outbound.rs`: Client WebSocket server and data broadcasting
- `backend/src/math/`: Mathematical calculations for trading indicators
- `frontend/src/lib/trading-charts/`: Custom chart rendering engine with Canvas-based components
- `frontend/src/lib/components/Chart.svelte`: Main chart component orchestrating data display

## Development Commands

### Frontend (SvelteKit)
```bash
cd frontend
npm run dev          # Start development server
npm run build        # Production build
npm run preview      # Preview production build
npm run lint         # Run ESLint and Prettier checks
npm run format       # Format code with Prettier
```

### Backend (Rust)
```bash
cd backend
cargo run           # Run development server
cargo build         # Build project
cargo build --release  # Production build
```

### Python Backend
```bash
cd python_backend
python -m venv venv
source venv/bin/activate  # On Windows: venv\Scripts\activate
pip install -r requirements.txt
python calculate_candlestick.py
python filter_trades.py
```

## Key Technical Details

### WebSocket Communication
- Backend runs on WebSocket server pushing real-time data to frontend
- Shared memory buffer (`DATA`) stores trading data across threads
- Broadcast channels distribute updates to multiple connected clients

### Chart Rendering
- Custom Canvas-based rendering engine in `frontend/src/lib/trading-charts/`
- Modular indicator system (DeviationBands, Premium, TapeSpeed, etc.)
- Real-time crosshair and overlay functionality
- Scaling engine handles zoom and pan operations

### Data Processing
- Mathematical utilities in `backend/src/math/` handle rolling calculations
- Python scripts provide additional data processing capabilities
- Trade filtering and candlestick generation handled separately

## Technology Stack

- **Frontend**: Svelte 5, SvelteKit, TailwindCSS, Vite
- **Backend**: Rust with Tokio, Axum, WebSocket (tokio-tungstenite)
- **Python**: NumPy, Pandas, Matplotlib, OpenCV
- **Styling**: TailwindCSS with custom UI components using bits-ui