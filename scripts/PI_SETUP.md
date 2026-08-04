# Raspberry Pi Crypto Trading Collector Setup

### Check Status
```bash
ssh pi@192.168.68.101
~/check_collector.sh
```

### Update Application
```bash
cd /mnt/ssd/trading-app
ps aux | grep backend
sudo kill pid
bash ./scripts/prune_data.sh
bash ./scripts/pi_update.sh
```

### View Live Logs
```bash
sudo journalctl -u trade-collector -f
```

### Access Dashboard
- **Local Network**: http://crypto-pi.local
- **Via Tailscale**: http://[tailscale-ip]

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

# Update system
sudo apt update && sudo apt upgrade -y

# Install essentials
sudo apt install -y git htop iotop ncdu tmux screen
```

### 4. Setup M.2 SSD Storage

```bash
# Find your SSD (should be /dev/sda)
lsblk -o NAME,FSTYPE,SIZE,MOUNTPOINT /dev/sda
sudo fdisk -l /dev/sda

# Remove old partitions if fdisk reports "All space for primary partitions is in use"
sudo fdisk /dev/sda
# Type: p (print current partitions)
# Type: d (delete) → enter the partition number shown
# Repeat `d` until no partitions remain
# Optional but recommended: type g to create a new GPT table (or o for MBR)
# When the table is empty, create the partition that fills the drive:
# Type: n (new)
# Partition number: 1
# First sector: (press Enter for default)
# Last sector: (press Enter for default to use all space)
# Type: w (write and exit)
sudo partprobe /dev/sda  # reload partition table without rebooting

# Format the SSD
sudo mkfs.ext4 -F /dev/sda1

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

# Set CPU to performance mode for the current session
echo 'performance' | sudo tee /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor

# Install cpupower (replacement for cpufrequtils on modern Raspberry Pi OS releases)
sudo apt install -y linux-cpupower

# Enforce performance governor and make it persistent
sudo cpupower frequency-set -g performance
sudo tee /etc/systemd/system/cpupower-performance.service <<'EOF'
[Unit]
Description=Force CPU performance governor
After=multi-user.target

[Service]
Type=oneshot
ExecStart=/usr/bin/cpupower frequency-set -g performance

[Install]
WantedBy=multi-user.target
EOF
sudo systemctl daemon-reload
sudo systemctl enable --now cpupower-performance.service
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

# Build the backend from the workspace root (this will take 10-15 minutes)
cd /mnt/ssd/trading-app
cargo build --profile release-pi -p backend
```

The application will store all trade data in `/mnt/ssd/trading-app/backend/trade_data/` automatically.

For LAN access behind nginx, update `backend/config.toml` deliberately:

```toml
[server]
host = "0.0.0.0"

[security]
allow_insecure_http = true # nginx/Tailscale is the trusted ingress boundary
```

Build the static dashboard after installing Node.js 22 or newer:

```bash
cd /mnt/ssd/trading-app/frontend
npm ci
npm run build
# Serve /mnt/ssd/trading-app/frontend/build with nginx.
```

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
nordvpn login --token "e9f2ab6cf8dafc324041f868c6dcfe17f36e780b4b898a2868e345710dd21884"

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

# Check VPN status
nordvpn status

# Test that the backend can connect to Binance
cd /mnt/ssd/trading-app
./target/release-pi/backend
# Press Ctrl+C to stop after confirming it connects to Binance
```

#### Important Notes

- **Kill Switch MUST be OFF** - Otherwise you'll lose SSH access
- **Whitelist preserves local access** - Dashboard remains accessible at crypto-pi.local
- **Auto-reconnect** - VPN reconnects automatically if connection drops
- **Only Binance traffic** - Everything else uses your regular internet
- **Performance** - NordLynx (WireGuard) is faster than OpenVPN

### 10. Optional: Setup Tailscale for Remote Access

```bash
# Install Tailscale (for secure remote SSH, not for trading)
curl -fsSL https://tailscale.com/install.sh | sh

# Start Tailscale
sudo tailscale up

# Follow the URL to authenticate
# Now you can SSH to your Pi from anywhere using its Tailscale IP
```
