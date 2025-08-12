# Raspberry Pi Trading Collector Setup

## What You Need
- Raspberry Pi 4/5 (2GB+ RAM) - $35-60
- MicroSD Card (32GB+) - $10  
- Power Supply - $10
- **Total: ~$55-80**

## Quick Setup (30 minutes)

### 1. Flash Raspberry Pi OS
- Download [Raspberry Pi Imager](https://www.raspberrypi.com/software/)
- Choose "Raspberry Pi OS Lite (64-bit)"
- Enable SSH and configure WiFi during setup
- Flash to SD card

### 2. SSH into Your Pi
```bash
ssh pi@raspberrypi.local
# Default password: raspberry (change it!)
```

### 3. Run Complete Setup
```bash
# Download and run the setup script
curl -O https://raw.githubusercontent.com/YOUR_GITHUB/trading-app/main/scripts/pi_complete_setup.sh
chmod +x pi_complete_setup.sh
./pi_complete_setup.sh
```

This script will:
- Install all dependencies (Rust, Node.js, nginx)
- Build the backend and frontend
- Setup systemd service for auto-restart
- Configure nginx web server
- Install Tailscale for secure remote access

### 4. Setup Tailscale (Secure Remote Access)
```bash
# The script will prompt you to authorize Tailscale
# Visit the URL shown and login with Google/GitHub/Microsoft
```

### 5. Access Your Dashboard

**From Home Network:**
```
http://raspberrypi.local
```

**From Anywhere (via Tailscale):**
1. Install Tailscale on your phone/laptop
2. Login with same account
3. Access: `http://raspberrypi` or `http://[tailscale-ip]`

## Daily Usage

### Check Status
```bash
ssh pi@raspberrypi.local
~/check_collector.sh
```

### View Logs
```bash
sudo journalctl -u trade-collector -f
```

### Update Code
```bash
cd ~/trading-app
git pull
cargo build --release
sudo systemctl restart trade-collector
```

### Sync Data to Your Computer
```bash
# From your main computer
python scripts/sync_from_pi.py --pi raspberrypi.local --continuous 60
```

## Monitoring

The Pi will show you:
- Connected/Disconnected status
- Trades collected today
- Disk space used
- API endpoints for data access

## Troubleshooting

**Can't connect?**
```bash
# Find Pi's IP address
ping raspberrypi.local
# Or check your router's connected devices
```

**Service not running?**
```bash
sudo systemctl status trade-collector
sudo systemctl restart trade-collector
```

**Disk full?**
```bash
# Check disk usage
df -h
# Clean old logs
sudo journalctl --vacuum-time=7d
```

## That's It!

Your Pi is now collecting trade data 24/7. It will:
- Never miss a trade
- Auto-restart if something fails
- Store months of data
- Serve your frontend
- Be accessible from anywhere via Tailscale

Cost: ~$0.50/month in electricity
Reliability: 99.9% uptime