# Complete Raspberry Pi Trading Data Setup Guide

## What You'll Build
A 24/7 trading data collection system that:
- Never misses a trade (even when your main computer is off)
- Stores all data locally on the Pi
- Serves data to your frontend via WebSocket/REST API
- Automatically recovers from connection issues

## Hardware Shopping List
- **Raspberry Pi 4 or 5** (2GB+ RAM): $35-60
- **32GB+ MicroSD Card**: $10
- **Power Supply**: $10
- **Case (optional)**: $10
- **Total**: ~$65-90

## Quick Setup Steps

### 1. Flash Raspberry Pi OS
1. Download [Raspberry Pi Imager](https://www.raspberrypi.com/software/)
2. Flash "Raspberry Pi OS Lite (64-bit)" to SD card
3. Enable SSH and configure WiFi during imaging

### 2. Initial Pi Setup
```bash
# SSH into your Pi
ssh pi@raspberrypi.local

# Run the automated setup script
curl -O https://raw.githubusercontent.com/YOUR_USERNAME/trading-app/main/scripts/pi_setup.sh
chmod +x pi_setup.sh
./pi_setup.sh
```

### 3. Connect Your Frontend

#### Option A: Direct Connection
```bash
# In frontend/.env
VITE_WS_URL=ws://raspberrypi.local:3001/ws

# Start frontend
cd frontend
npm run dev
```

#### Option B: Dynamic Switching
Open your frontend, press F12 for console:
```javascript
// Switch to Pi
setDataSource('pi')

// Switch back to local
setDataSource('local')
```

### 4. Monitor & Sync Data

#### Check Pi Status
```bash
ssh pi@raspberrypi.local
~/check_collector.sh
```

#### Sync Data to Main Computer
```bash
# One-time sync
python scripts/sync_from_pi.py --pi raspberrypi.local --today

# Continuous sync every minute
python scripts/sync_from_pi.py --pi raspberrypi.local --continuous 60

# Or use rsync for bulk transfer
./scripts/sync_rsync.sh raspberrypi.local
```

## API Endpoints

Your Pi exposes these endpoints:

- **WebSocket**: `ws://raspberrypi.local:3001/ws` (real-time data)
- **Status**: `http://raspberrypi.local:3001/api/status`
- **Today's Data**: `http://raspberrypi.local:3001/api/trades/today`
- **Historical**: `http://raspberrypi.local:3001/api/trades/date/2024-01-15`
- **Range**: `http://raspberrypi.local:3001/api/trades/range?start=2024-01-01&end=2024-01-31`

## Maintenance

### View Logs
```bash
ssh pi@raspberrypi.local
sudo journalctl -u trade-collector -f
```

### Restart Service
```bash
sudo systemctl restart trade-collector
```

### Update Code
```bash
cd ~/trading-app
git pull
cd backend
cargo build --release
sudo systemctl restart trade-collector
```

### Backup Data
```bash
# From your main computer
rsync -avz pi@raspberrypi.local:~/trading-app/backend/trade_data/ ./backups/
```

## Troubleshooting

### Can't Find Pi on Network
```bash
# Try IP instead of hostname
ping raspberrypi.local

# Or scan network
arp -a | grep raspberry

# Or use the discovery script
python scripts/sync_from_pi.py --discover
```

### Service Not Running
```bash
sudo systemctl status trade-collector
sudo journalctl -u trade-collector --no-pager | tail -50
```

### Disk Space Issues
```bash
# Check disk usage
df -h

# Clean old data (keeps last 30 days)
find ~/trading-app/backend/trade_data -name "*.jsonl" -mtime +30 -delete
```

## Performance Tips

1. **Use Ethernet** instead of WiFi for stability
2. **Add a heatsink** if running 24/7
3. **Use a quality SD card** (Samsung EVO, SanDisk Ultra)
4. **Enable log rotation** (already in setup script)
5. **Monitor temperature**: `vcgencmd measure_temp`

## Data Storage Estimates

- ~50MB per day of BTC/USDT trades
- 32GB SD card = ~600 days of data
- 128GB SD card = ~2400 days of data

## Next Steps

1. Set up automated backups to cloud storage
2. Add more trading pairs
3. Create alerts for connection issues
4. Add Grafana for monitoring dashboards

Your Raspberry Pi is now a dedicated trading data server that ensures you never miss market data!