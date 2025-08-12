#!/bin/bash

# Complete Raspberry Pi Setup for Trading Data Collection
# This single script sets up everything you need

set -e

echo "🚀 Raspberry Pi Trading Collector Setup"
echo "======================================="
echo ""

# Colors for output
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m'

# Step 1: System Update
echo -e "${YELLOW}Step 1: Updating system packages...${NC}"
sudo apt update && sudo apt upgrade -y
sudo apt install -y git build-essential pkg-config libssl-dev screen htop

# Step 2: Install Rust
if ! command -v cargo &> /dev/null; then
    echo -e "${YELLOW}Step 2: Installing Rust...${NC}"
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    source $HOME/.cargo/env
else
    echo -e "${GREEN}✓ Rust already installed${NC}"
fi

# Step 3: Install Node.js (for frontend)
echo -e "${YELLOW}Step 3: Installing Node.js...${NC}"
curl -fsSL https://deb.nodesource.com/setup_20.x | sudo -E bash -
sudo apt-get install -y nodejs

# Step 4: Install nginx
echo -e "${YELLOW}Step 4: Installing nginx web server...${NC}"
sudo apt-get install -y nginx

# Step 5: Clone repository
if [ ! -d "$HOME/trading-app" ]; then
    echo -e "${YELLOW}Step 5: Cloning repository...${NC}"
    read -p "Enter your GitHub username: " github_user
    git clone "https://github.com/$github_user/trading-app.git" "$HOME/trading-app"
else
    echo -e "${GREEN}✓ Repository exists${NC}"
    cd "$HOME/trading-app" && git pull
fi

# Step 6: Build backend
echo -e "${YELLOW}Step 6: Building Rust backend (10-15 minutes)...${NC}"
cd "$HOME/trading-app/backend"
cargo build --release

# Step 7: Build frontend  
echo -e "${YELLOW}Step 7: Building frontend (5 minutes)...${NC}"
cd "$HOME/trading-app/frontend"

# Set production WebSocket to use relative path (nginx will proxy)
cat > .env.production << 'EOF'
VITE_WS_URL=/ws
EOF

npm install
npm run build

# Step 8: Setup systemd service
echo -e "${YELLOW}Step 8: Creating systemd service...${NC}"
sudo tee /etc/systemd/system/trade-collector.service > /dev/null << EOF
[Unit]
Description=Binance Trade Data Collector
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=$USER
WorkingDirectory=$HOME/trading-app/backend
ExecStart=$HOME/trading-app/backend/target/release/backend
Restart=always
RestartSec=10
Environment="RUST_LOG=info"

# Resource limits for Pi
MemoryMax=1G
CPUQuota=80%

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable trade-collector
sudo systemctl start trade-collector

# Step 9: Configure nginx
echo -e "${YELLOW}Step 9: Configuring nginx...${NC}"
sudo tee /etc/nginx/sites-available/trading-app > /dev/null << 'EOF'
server {
    listen 80;
    listen [::]:80;
    server_name _;
    
    # Frontend files
    root /home/pi/trading-app/frontend/dist;
    index index.html;
    
    # Compression
    gzip on;
    gzip_types text/plain text/css application/javascript application/json;
    
    # Frontend routes
    location / {
        try_files $uri $uri/ /index.html;
    }
    
    # WebSocket proxy
    location /ws {
        proxy_pass http://127.0.0.1:3001/ws;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 86400;
    }
    
    # REST API proxy
    location /api {
        proxy_pass http://127.0.0.1:3001/api;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
    }
}
EOF

sudo ln -sf /etc/nginx/sites-available/trading-app /etc/nginx/sites-enabled/
sudo rm -f /etc/nginx/sites-enabled/default
sudo nginx -t
sudo systemctl restart nginx
sudo systemctl enable nginx

# Step 10: Install Tailscale
echo -e "${YELLOW}Step 10: Installing Tailscale for secure remote access...${NC}"
curl -fsSL https://tailscale.com/install.sh | sh

# Step 11: Create helper scripts
echo -e "${YELLOW}Step 11: Creating helper scripts...${NC}"

# Status check script
cat > "$HOME/check_collector.sh" << 'EOF'
#!/bin/bash
echo "📊 Trading Collector Status"
echo "=========================="
echo ""
echo "Service: $(systemctl is-active trade-collector)"
echo "Uptime: $(systemctl show trade-collector --property=ActiveEnterTimestamp --value)"
echo ""
echo "Disk Usage:"
df -h | grep -E "^/dev/root"
echo ""
echo "Data Collected Today:"
find ~/trading-app/backend/trade_data -name "*.jsonl" -mtime -1 | wc -l
echo ""
echo "Latest Trade:"
tail -1 ~/trading-app/backend/trade_data/$(date +%Y-%m-%d)/*.jsonl 2>/dev/null | jq '.datetime' 2>/dev/null || echo "No data yet"
echo ""
echo "Access URLs:"
echo "  Local: http://$(hostname -I | cut -d' ' -f1)"
echo "  Tailscale: http://$(tailscale ip -4 2>/dev/null || echo 'Not connected')"
EOF
chmod +x "$HOME/check_collector.sh"

# Update script
cat > "$HOME/update_trading_app.sh" << 'EOF'
#!/bin/bash
cd ~/trading-app
git pull
cd backend && cargo build --release
cd ../frontend && npm install && npm run build
sudo systemctl restart trade-collector nginx
echo "✅ Updated!"
EOF
chmod +x "$HOME/update_trading_app.sh"

# Step 12: Start Tailscale
echo -e "${YELLOW}Step 12: Starting Tailscale...${NC}"
sudo tailscale up

# Done!
echo ""
echo -e "${GREEN}================================${NC}"
echo -e "${GREEN}✅ Setup Complete!${NC}"
echo -e "${GREEN}================================${NC}"
echo ""
echo "📊 Local Access:"
echo "   http://$(hostname -I | cut -d' ' -f1)"
echo "   http://raspberrypi.local"
echo ""
echo "🔐 Remote Access via Tailscale:"
echo "   1. Authorize this device using the link above"
echo "   2. Install Tailscale on your phone/laptop"  
echo "   3. Access: http://raspberrypi"
echo ""
echo "🛠️ Commands:"
echo "   Check status: ~/check_collector.sh"
echo "   View logs: sudo journalctl -u trade-collector -f"
echo "   Update: ~/update_trading_app.sh"
echo ""
echo "📱 Your trading data collector is running 24/7!"