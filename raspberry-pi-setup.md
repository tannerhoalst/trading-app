# Raspberry Pi 24/7 Trading Data Collector

## Hardware Requirements
- Raspberry Pi 4 (2GB RAM minimum) or Pi 5 - ~$35-60
- MicroSD card (32GB+) - ~$10
- Power supply - ~$10
- Optional: Ethernet cable for stable connection

## Initial Setup

### 1. Install Raspberry Pi OS Lite (64-bit)
```bash
# Use Raspberry Pi Imager to flash the SD card
# Enable SSH during setup
# Configure WiFi if not using ethernet
```

### 2. SSH into your Pi
```bash
ssh pi@raspberrypi.local
# Or find IP: ssh pi@192.168.1.xxx
```

### 3. Install Dependencies
```bash
# Update system
sudo apt update && sudo apt upgrade -y

# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source $HOME/.cargo/env

# Install git and build tools
sudo apt install -y git build-essential pkg-config libssl-dev
```

### 4. Deploy the Collector
```bash
# Clone your repo
git clone https://github.com/YOUR_USERNAME/trading-app.git
cd trading-app/backend

# Build (this will take ~10-15 minutes on Pi)
cargo build --release

# Create systemd service
sudo nano /etc/systemd/system/trade-collector.service
```

Add this content:
```ini
[Unit]
Description=Binance Trade Collector
After=network.target

[Service]
Type=simple
User=pi
WorkingDirectory=/home/pi/trading-app/backend
ExecStart=/home/pi/trading-app/backend/target/release/backend
Restart=always
RestartSec=10
Environment="RUST_LOG=info"

[Install]
WantedBy=multi-user.target
```

```bash
# Start the service
sudo systemctl daemon-reload
sudo systemctl enable trade-collector
sudo systemctl start trade-collector

# Check status
sudo systemctl status trade-collector
```

## Accessing Data from Your Main Computer

### Option 1: REST API (Real-time)
The backend already runs a WebSocket server. Let's add HTTP endpoints: