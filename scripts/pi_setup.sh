#!/bin/bash

# Raspberry Pi Crypto Collector Setup Script
# This script sets up a Raspberry Pi with M.2 SSD for crypto data collection

set -e  # Exit on error

echo "======================================"
echo "Raspberry Pi Crypto Collector Setup"
echo "======================================"
echo ""

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color

# Check if running on Raspberry Pi
if [ ! -f /proc/device-tree/model ]; then
    echo -e "${YELLOW}Warning: This doesn't appear to be a Raspberry Pi${NC}"
    read -p "Continue anyway? (y/n) " -n 1 -r
    echo
    if [[ ! $REPLY =~ ^[Yy]$ ]]; then
        exit 1
    fi
fi

echo -e "${GREEN}Step 1: System Update${NC}"
sudo apt update && sudo apt upgrade -y

echo -e "${GREEN}Step 2: Installing Essential Tools${NC}"
sudo apt install -y git htop iotop ncdu tmux screen build-essential pkg-config libssl-dev

echo -e "${GREEN}Step 3: Setting up M.2 SSD${NC}"
echo "Checking for SSD..."
if ! lsblk | grep -q sda; then
    echo -e "${RED}No SSD found at /dev/sda${NC}"
    echo "Please ensure your M.2 SSD is connected via the USB adapter"
    exit 1
fi

# Check if SSD is already formatted
if ! blkid /dev/sda1 2>/dev/null | grep -q ext4; then
    echo -e "${YELLOW}SSD needs formatting. This will ERASE all data on /dev/sda${NC}"
    read -p "Format SSD now? (y/n) " -n 1 -r
    echo
    if [[ $REPLY =~ ^[Yy]$ ]]; then
        # Create partition
        sudo parted /dev/sda --script mklabel gpt mkpart primary ext4 0% 100%
        sudo mkfs.ext4 /dev/sda1
    else
        echo "Skipping SSD format"
    fi
fi

# Mount SSD
if ! mountpoint -q /mnt/ssd; then
    echo "Mounting SSD..."
    sudo mkdir -p /mnt/ssd
    if ! grep -q "/dev/sda1" /etc/fstab; then
        echo '/dev/sda1 /mnt/ssd ext4 defaults,noatime 0 2' | sudo tee -a /etc/fstab
    fi
    sudo mount -a
    sudo chown -R pi:pi /mnt/ssd
fi

echo -e "${GREEN}Step 4: Performance Optimizations${NC}"

# Reduce SD card writes
if ! grep -q "tmpfs /tmp" /etc/fstab; then
    echo 'tmpfs /tmp tmpfs defaults,noatime,nosuid,size=100m 0 0' | sudo tee -a /etc/fstab
    echo 'tmpfs /var/tmp tmpfs defaults,noatime,nosuid,size=100m 0 0' | sudo tee -a /etc/fstab
fi

# Configure journald for RAM logging
if ! grep -q "Storage=volatile" /etc/systemd/journald.conf; then
    echo 'Storage=volatile' | sudo tee -a /etc/systemd/journald.conf
    echo 'RuntimeMaxUse=50M' | sudo tee -a /etc/systemd/journald.conf
    sudo systemctl restart systemd-journald
fi

# Set CPU governor to performance
sudo apt install -y cpufrequtils
echo 'GOVERNOR="performance"' | sudo tee /etc/default/cpufrequtils
for cpu in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do
    echo performance | sudo tee $cpu > /dev/null
done

# Optimize SSD
sudo tune2fs -o journal_data_writeback /dev/sda1 2>/dev/null || true

echo -e "${GREEN}Step 5: Installing Development Tools${NC}"

# Install Rust
if ! command -v cargo &> /dev/null; then
    echo "Installing Rust..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    source "$HOME/.cargo/env"
else
    echo "Rust already installed"
fi

# Install Node.js
if ! command -v node &> /dev/null; then
    echo "Installing Node.js..."
    curl -fsSL https://deb.nodesource.com/setup_20.x | sudo -E bash -
    sudo apt-get install -y nodejs
else
    echo "Node.js already installed"
fi

echo -e "${GREEN}Step 6: Cloning and Building Trading App${NC}"

cd /mnt/ssd

# Get repository URL
read -p "Enter your GitHub repository URL (e.g., https://github.com/username/trading-app): " REPO_URL

if [ -z "$REPO_URL" ]; then
    echo -e "${YELLOW}No repository URL provided, skipping app setup${NC}"
else
    # Clone if not exists
    if [ ! -d "trading-app" ]; then
        git clone "$REPO_URL" trading-app
    else
        echo "Repository already exists, pulling latest..."
        cd trading-app
        git pull
    fi

    cd /mnt/ssd/trading-app

    # Build backend
    if [ -d "backend" ]; then
        echo "Building Rust backend..."
        cd backend
        export CARGO_TARGET_DIR=/mnt/ssd/cargo-target
        $HOME/.cargo/bin/cargo build --release
        cd ..
    fi

    # Build frontend
    if [ -d "frontend" ]; then
        echo "Building frontend..."
        cd frontend
        npm install
        npm run build
        cd ..
    fi
fi

echo -e "${GREEN}Step 7: Setting up Web Server${NC}"
sudo apt install -y nginx

# Configure nginx
sudo tee /etc/nginx/sites-available/trading > /dev/null <<'EOF'
server {
    listen 80;
    server_name _;
    
    location / {
        root /mnt/ssd/trading-app/frontend/build;
        try_files $uri $uri/ /index.html;
    }
    
    location /api {
        proxy_pass http://localhost:3001;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection 'upgrade';
    }
    
    location /ws {
        proxy_pass http://localhost:3001;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection 'upgrade';
    }
}
EOF

sudo ln -sf /etc/nginx/sites-available/trading /etc/nginx/sites-enabled/
sudo rm -f /etc/nginx/sites-enabled/default
sudo systemctl restart nginx

echo -e "${GREEN}Step 8: Creating System Service${NC}"

sudo tee /etc/systemd/system/trade-collector.service > /dev/null <<'EOF'
[Unit]
Description=Crypto Trade Collector
After=network.target

[Service]
Type=simple
User=pi
WorkingDirectory=/mnt/ssd/trading-app/backend
Environment="RUST_LOG=info"
ExecStart=/mnt/ssd/trading-app/backend/target/release/backend
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable trade-collector

echo -e "${GREEN}Step 9: Installing Monitoring Scripts${NC}"

# Copy monitoring scripts
cp /mnt/ssd/trading-app/scripts/pi_monitor.sh ~/check_collector.sh 2>/dev/null || true
cp /mnt/ssd/trading-app/scripts/pi_update.sh ~/update_collector.sh 2>/dev/null || true
chmod +x ~/*.sh 2>/dev/null || true

echo -e "${GREEN}Step 10: Optional - Tailscale Setup${NC}"
read -p "Install Tailscale for remote access? (y/n) " -n 1 -r
echo
if [[ $REPLY =~ ^[Yy]$ ]]; then
    curl -fsSL https://tailscale.com/install.sh | sh
    echo -e "${YELLOW}Run 'sudo tailscale up' to authenticate${NC}"
fi

echo ""
echo -e "${GREEN}======================================"
echo "Setup Complete!"
echo "======================================"
echo ""
echo "Next steps:"
echo "1. Start the collector: sudo systemctl start trade-collector"
echo "2. Check status: ~/check_collector.sh"
echo "3. View logs: sudo journalctl -u trade-collector -f"
echo "4. Access dashboard: http://$(hostname -I | awk '{print $1}')"
echo ""
echo "Your SSD is mounted at: /mnt/ssd"
echo "Trade data will be stored at: /mnt/ssd/trade_data"