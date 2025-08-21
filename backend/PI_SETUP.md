# Raspberry Pi Crypto Trading Collector Setup

## Hardware Requirements
Based on your specific hardware setup:
- **Raspberry Pi 4 Model B (4GB RAM)**
- **SanDisk 32GB MicroSD Card** - For OS boot
- **TEAMGROUP MS30 512GB M.2 SSD** - For all data storage
- **GeeekPi X862 V2.0 M.2 Adapter** - Connects SSD via USB 3.1
- **15W USB-C Power Supply**

## Storage Architecture

### Why This Setup?
- **MicroSD**: Boot OS only (minimal writes, maximum longevity)
- **M.2 SSD**: All data and applications (530MB/s speed vs 120MB/s on SD)
- **No BerryBoot**: Unnecessary complexity for a dedicated crypto server

### Storage Layout

**MicroSD (32GB) - OS Only:**
```
/ (root): 8GB - OS files
/boot: 512MB - Boot partition  
/home: 4GB - User files, scripts
/var/log: 2GB - System logs
SWAP: 2GB - Emergency swap
```

**M.2 SSD (512GB) - All Data:**
```
/mnt/ssd/
├── trade_data/      # JSONL storage (~170MB/day)
├── sqlite_db/       # SQLite indexes  
├── trading-app/     # Application code
└── backups/         # Automated backups
```

## Step-by-Step Setup

### 1. Download Raspberry Pi Imager
- **Mac**: https://www.raspberrypi.com/software/
- **Windows**: https://www.raspberrypi.com/software/
- **Linux**: `sudo apt install rpi-imager` or download from website

### 2. Flash the MicroSD Card

1. Insert MicroSD into your computer (use the USB adapter if needed)
2. Open Raspberry Pi Imager
3. **CHOOSE OS**: Select "Raspberry Pi OS (other)" → "Raspberry Pi OS Lite (64-bit)"
4. **CHOOSE STORAGE**: Select your 32GB MicroSD card
5. **Click the ⚙️ (Settings) icon** and configure:
   - Enable SSH: ✓
   - Set hostname: `crypto-pi`
   - Set username/password: `pi` / (choose secure password)
   - Configure WiFi: Enter your network details
   - Set timezone: Your location
6. **WRITE** the image (takes ~5-10 minutes)

### 3. Initial Boot Configuration

```bash
# From your Mac/PC, SSH into the Pi
ssh pi@crypto-pi.local
sudo shutdown -h now

# Update system
sudo apt update && sudo apt upgrade -y

# Install essentials
sudo apt install -y git htop iotop ncdu tmux screen
```

### 4. Setup M.2 SSD Storage

```bash
# Find your SSD (should be /dev/sda)
sudo fdisk -l

# Create partition (if not already done)
sudo fdisk /dev/sda
# Type: n (new partition)
# Type: p (primary)
# Partition number: 1
# First sector: (press Enter for default)
# Last sector: (press Enter for default)
# Type: w (write and exit)

# Format the SSD
sudo mkfs.ext4 /dev/sda1

# Create mount point
sudo mkdir -p /mnt/ssd

# Mount permanently
echo '/dev/sda1 /mnt/ssd ext4 defaults,noatime 0 2' | sudo tee -a /etc/fstab
sudo mount -a

# Verify it's mounted
df -h /mnt/ssd

# Set ownership
sudo chown -R pi:pi /mnt/ssd

# Optimize for SSD
sudo tune2fs -o journal_data_writeback /dev/sda1

# Reload systemd
sudo systemctl daemon-reload
```

### 5. Performance Optimizations

```bash
# Reduce SD card writes by using RAM for temp files
echo 'tmpfs /tmp tmpfs defaults,noatime,nosuid,size=100m 0 0' | sudo tee -a /etc/fstab
echo 'tmpfs /var/tmp tmpfs defaults,noatime,nosuid,size=100m 0 0' | sudo tee -a /etc/fstab

# Move logs to RAM (reduce SD wear)
echo 'Storage=volatile' | sudo tee -a /etc/systemd/journald.conf
echo 'RuntimeMaxUse=50M' | sudo tee -a /etc/systemd/journald.conf

# Set CPU to performance mode
echo 'performance' | sudo tee /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor

# Make it permanent
sudo apt install -y cpufrequtils
echo 'GOVERNOR="performance"' | sudo tee /etc/default/cpufrequtils
```

### 6. Install Rust and Clone Repository

**Manual installation (recommended):**

```bash
# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# Press 1 for default installation

# Load Rust environment
source $HOME/.cargo/env

# Verify installation
rustc --version
cargo --version

# Clone repository to SSD
cd /mnt/ssd
ssh-keygen -t ed25519 -C "tanner.hoalst@gmail.com"
cat ~/.ssh/id_ed25519.pub
git clone git@github.com:tannerhoalst/trading-app.git

# Create data directory on SSD
mkdir -p /mnt/ssd/trading-app/backend/trade_data

# Build the backend (this will take 10-15 minutes)
cd /mnt/ssd/trading-app/backend
cargo build --release
```

The application will store all trade data in `/mnt/ssd/trading-app/backend/trade_data/` automatically.

### 7. Setup NordVPN (Required for Binance Access)

Binance requires VPN access from certain regions. This setup routes ONLY Binance traffic through VPN, keeping SSH and local access direct:

```bash
# Install NordVPN
sh <(curl -sSf https://downloads.nordcdn.com/apps/linux/install.sh)

# Set up NordVPN permissions
sudo groupadd nordvpn
sudo usermod -aG nordvpn $USER

# Apply group changes without rebooting
newgrp nordvpn

# Login to NordVPN using token authentication (more reliable for SSH sessions)
# Option 1: Token-based login (RECOMMENDED for SSH)
# 1. On your computer, go to: https://my.nordaccount.com/dashboard/nordvpn/
# 2. Log in with your NordVPN credentials
# 3. Find "Services" → "NordVPN" → "Manual Setup" section
# 4. Under "Service credentials (manual setup)", click "Generate new token"
# 5. Copy the access token that appears
# 6. Back on the Pi, login with the token:
nordvpn login --token "e9f2ab9766b7bb9b85a48ae3a73526f583fad692de96a9ed7d9bff6ee071f04d"

# Verify login was successful
nordvpn account
# Should show your email and account details

# Configure NordVPN for split tunneling
nordvpn set technology nordlynx  # WireGuard - faster than OpenVPN
nordvpn set killswitch off        # CRITICAL: Keeps SSH working if VPN drops
nordvpn set autoconnect on
nordvpn set cybersec on           # Blocks malware domains

# Whitelist local network and SSH (everything except Binance goes direct)
nordvpn whitelist add subnet 192.168.0.0/16  # Local network
nordvpn whitelist add subnet 10.0.0.0/8      # Local network  
nordvpn whitelist add subnet 172.16.0.0/12   # Docker/local services
nordvpn whitelist add port 22                # SSH access

# Connect to optimal server
nordvpn connect Mexico  # Or specific city: nordvpn connect mx51

# Create routing rules for Binance domains only
cat << 'EOF' > ~/setup_binance_vpn.sh
#!/bin/bash
# Routes only Binance traffic through VPN

# Get Binance IPs
BINANCE_IPS=$(dig +short stream.binance.com api.binance.com fstream.binance.com | grep -E '^[0-9]')

# Mark Binance traffic
for IP in $BINANCE_IPS; do
    sudo iptables -t mangle -A OUTPUT -d $IP -j MARK --set-mark 0x1
done

# Route marked packets through VPN
VPN_GW=$(ip route | grep -E 'dev (nordlynx|nordtun)' | head -1 | awk '{print $3}')
if [ ! -z "$VPN_GW" ]; then
    sudo ip rule add fwmark 0x1 table 100
    sudo ip route add default via $VPN_GW table 100
    echo "✅ Binance traffic now routed through VPN"
else
    echo "❌ VPN not connected"
fi
EOF

chmod +x ~/setup_binance_vpn.sh
./setup_binance_vpn.sh

# Make routing persistent across reboots
sudo apt install -y iptables-persistent
sudo netfilter-persistent save

# Add to crontab to run on reboot
(crontab -l 2>/dev/null; echo "@reboot sleep 30 && /home/pi/setup_binance_vpn.sh") | crontab -
```

#### Verify VPN is Working

```bash
# Your public IP (should show your regular ISP, NOT VPN)
curl ifconfig.me
echo ""

# Binance API test (should go through VPN)
curl -s https://api.binance.com/api/v3/ping && echo " ✅ Binance connected"

# Check VPN status
nordvpn status

# Test that the backend can connect to Binance
cd /mnt/ssd/trading-app/backend
./target/release/backend
# Press Ctrl+C to stop after confirming it connects to Binance
```

#### Important Notes

- **Kill Switch MUST be OFF** - Otherwise you'll lose SSH access
- **Whitelist preserves local access** - Dashboard remains accessible at crypto-pi.local
- **Auto-reconnect** - VPN reconnects automatically if connection drops
- **Only Binance traffic** - Everything else uses your regular internet
- **Performance** - NordLynx (WireGuard) is faster than OpenVPN

### 8. Setup Auto-Start Service

Create a systemd service to run the collector automatically:

```bash
# Create service file
sudo tee /etc/systemd/system/trading-collector.service << EOF
[Unit]
Description=Trading Data Collector
After=network.target

[Service]
Type=simple
User=pi
WorkingDirectory=/mnt/ssd/trading-app/backend
ExecStart=/mnt/ssd/trading-app/backend/target/release/backend
Restart=always
RestartSec=10
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
EOF

# Enable and start the service
sudo systemctl daemon-reload
sudo systemctl enable trading-collector
sudo systemctl start trading-collector

# Check status
sudo systemctl status trading-collector

# View logs
sudo journalctl -u trading-collector -f
```

### 9. Monitoring Scripts

After setup, you'll have these scripts available:

```bash
# Check collector status and stats
~/check_collector.sh

# Update code from git and rebuild
~/update_collector.sh
```

These scripts are copied from:
- `scripts/pi_monitor.sh` → `~/check_collector.sh`
- `scripts/pi_update.sh` → `~/update_collector.sh`

### 10. Optional: Setup Tailscale for Remote Access

```bash
# Install Tailscale (for secure remote SSH, not for trading)
curl -fsSL https://tailscale.com/install.sh | sh

# Start Tailscale
sudo tailscale up

# Follow the URL to authenticate
# Now you can SSH to your Pi from anywhere using its Tailscale IP
```

## Daily Usage

### Check Status
```bash
ssh pi@crypto-pi.local
~/check_collector.sh
```

### View Live Logs
```bash
sudo journalctl -u trade-collector -f
```

### Update Application
```bash
ssh pi@crypto-pi.local
~/update_collector.sh
```

### Sync Data to Your Mac
```bash
# From your Mac, sync today's data
python scripts/sync_from_pi.py --pi crypto-pi.local --today

# Continuous sync every 60 seconds
python scripts/sync_from_pi.py --pi crypto-pi.local --continuous 60
```

### Access Dashboard
- **Local Network**: http://crypto-pi.local
- **Via Tailscale**: http://[tailscale-ip]

## Monitoring & Maintenance

### Storage Health
```bash
# Check SSD health
sudo apt install -y smartmontools
sudo smartctl -a /dev/sda

# Check disk usage
df -h /mnt/ssd
du -sh /mnt/ssd/trade_data/*
```

### Performance Monitoring
```bash
# Real-time system stats
htop

# IO stats
iotop

# Network usage
iftop
```

### Backup Strategy
```bash
# Create daily backup script
cat << 'EOF' > /home/pi/backup_data.sh
#!/bin/bash
BACKUP_DIR="/mnt/ssd/backups/$(date +%Y-%m-%d)"
mkdir -p $BACKUP_DIR
rsync -av --progress /mnt/ssd/trade_data/ $BACKUP_DIR/
echo "Backup completed to $BACKUP_DIR"
EOF
chmod +x /home/pi/backup_data.sh

# Add to crontab for daily backups at 2 AM
(crontab -l 2>/dev/null; echo "0 2 * * * /home/pi/backup_data.sh") | crontab -
```

## Troubleshooting

### Can't Connect to Pi?
```bash
# From your Mac, find Pi's IP
arp -a | grep raspberry
# Or use
ping crypto-pi.local
```

### SSD Not Mounting?
```bash
# Check if SSD is recognized
lsusb
lsblk

# Manual mount
sudo mount /dev/sda1 /mnt/ssd
```

### Service Won't Start?
```bash
# Check service logs
sudo systemctl status trade-collector
sudo journalctl -u trade-collector -n 50

# Restart service
sudo systemctl restart trade-collector
```

### Memory Issues?
```bash
# Check memory usage
free -m

# Clear cache if needed
sync && echo 3 | sudo tee /proc/sys/vm/drop_caches
```

### Network Issues?
```bash
# Test Binance connectivity
curl -s https://api.binance.com/api/v3/ping

# Check WebSocket connection
curl -s https://stream.binance.com:9443/ws/btcusdt@trade
```

### Disk Full?
```bash
# Check disk usage
df -h

# Clean old logs
sudo journalctl --vacuum-time=7d

# Find large files
ncdu /mnt/ssd
```

## Performance Expectations

With your hardware setup:
- **CPU Usage**: <5% during normal operation
- **Memory Usage**: ~200-300MB for the application
- **SSD Write Speed**: ~170MB/day for BTC/USDT
- **Network Bandwidth**: ~1-2MB/s for data streams
- **Storage Capacity**: 512GB = ~2.5 years of data

## Data Storage Estimates

| Timeframe | JSONL Size | SQLite Index | Total |
|-----------|------------|--------------|-------|
| Per Hour | ~7MB | ~4MB | ~11MB |
| Per Day | ~170MB | ~100MB | ~270MB |
| Per Month | ~5GB | ~3GB | ~8GB |
| Per Year | ~60GB | ~36GB | ~96GB |

Your 512GB SSD can store approximately 5 years of trading data!

## Summary

Your Pi is now a dedicated crypto data collector that:
- ✅ Boots from MicroSD (minimal wear)
- ✅ Stores all data on fast M.2 SSD
- ✅ Auto-starts on boot
- ✅ Recovers from crashes
- ✅ Accessible remotely
- ✅ Costs ~$0.50/month in electricity

With 99.9% uptime, you'll never miss a trade!