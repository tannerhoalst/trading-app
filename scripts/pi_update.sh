#!/bin/bash

# Crypto Collector Update Script
# Updates code from git, rebuilds, and restarts the service

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

echo -e "${BLUE}======================================${NC}"
echo -e "${BLUE}     Updating Crypto Collector        ${NC}"
echo -e "${BLUE}======================================${NC}"
echo ""

# Check if trading-app directory exists
if [ ! -d "/mnt/ssd/trading-app" ]; then
    echo -e "${RED}Error: /mnt/ssd/trading-app not found${NC}"
    echo "Please run the setup script first"
    exit 1
fi

cd /mnt/ssd/trading-app

# Save current commit hash
OLD_COMMIT=$(git rev-parse HEAD 2>/dev/null || echo "unknown")

echo -e "${YELLOW}Pulling latest code...${NC}"
git pull

# Check if there were any changes
NEW_COMMIT=$(git rev-parse HEAD 2>/dev/null || echo "unknown")

if [ "$OLD_COMMIT" = "$NEW_COMMIT" ]; then
    echo -e "${GREEN}Already up to date${NC}"
    read -p "Rebuild anyway? (y/n) " -n 1 -r
    echo
    if [[ ! $REPLY =~ ^[Yy]$ ]]; then
        exit 0
    fi
else
    echo -e "${GREEN}Updated from ${OLD_COMMIT:0:7} to ${NEW_COMMIT:0:7}${NC}"
    # Show what changed
    echo ""
    echo "Changes:"
    git log --oneline ${OLD_COMMIT}..${NEW_COMMIT} | head -10
    echo ""
fi

# Check what needs to be rebuilt
REBUILD_BACKEND=false
REBUILD_FRONTEND=false

# Check for backend changes
if git diff --name-only ${OLD_COMMIT}..${NEW_COMMIT} 2>/dev/null | grep -q "^backend/"; then
    REBUILD_BACKEND=true
fi

# Check for frontend changes
if git diff --name-only ${OLD_COMMIT}..${NEW_COMMIT} 2>/dev/null | grep -q "^frontend/"; then
    REBUILD_FRONTEND=true
fi

# If can't determine, ask user
if [ "$OLD_COMMIT" = "$NEW_COMMIT" ] || [ "$OLD_COMMIT" = "unknown" ]; then
    echo "What would you like to rebuild?"
    echo "1) Backend only"
    echo "2) Frontend only"
    echo "3) Both"
    echo "4) Cancel"
    read -p "Choice (1-4): " -n 1 -r
    echo
    case $REPLY in
        1) REBUILD_BACKEND=true; REBUILD_FRONTEND=false;;
        2) REBUILD_BACKEND=false; REBUILD_FRONTEND=true;;
        3) REBUILD_BACKEND=true; REBUILD_FRONTEND=true;;
        4) exit 0;;
        *) REBUILD_BACKEND=true; REBUILD_FRONTEND=false;;
    esac
fi

# Rebuild backend if needed
if [ "$REBUILD_BACKEND" = true ]; then
    echo -e "${YELLOW}Building Rust backend...${NC}"
    cd backend
    
    # Ensure cargo is in PATH
    if [ -f "$HOME/.cargo/env" ]; then
        source "$HOME/.cargo/env"
    fi
    
    export CARGO_TARGET_DIR=/mnt/ssd/cargo-target
    
    # Build in release mode
    if cargo build --release; then
        echo -e "${GREEN}Backend build successful${NC}"
    else
        echo -e "${RED}Backend build failed${NC}"
        exit 1
    fi
    
    cd ..
fi

# Rebuild frontend if needed
if [ "$REBUILD_FRONTEND" = true ]; then
    echo -e "${YELLOW}Building frontend...${NC}"
    cd frontend
    
    # Install dependencies if package.json changed
    if git diff --name-only ${OLD_COMMIT}..${NEW_COMMIT} 2>/dev/null | grep -q "frontend/package.json"; then
        echo "Installing dependencies..."
        npm install
    fi
    
    # Build frontend
    if npm run build; then
        echo -e "${GREEN}Frontend build successful${NC}"
    else
        echo -e "${RED}Frontend build failed${NC}"
        exit 1
    fi
    
    cd ..
fi

# Restart service if backend was rebuilt
if [ "$REBUILD_BACKEND" = true ]; then
    echo -e "${YELLOW}Restarting trade collector service...${NC}"
    sudo systemctl restart trade-collector
    
    # Wait a moment for service to start
    sleep 2
    
    # Check if service is running
    if systemctl is-active trade-collector > /dev/null 2>&1; then
        echo -e "${GREEN}Service restarted successfully${NC}"
    else
        echo -e "${RED}Service failed to start${NC}"
        echo "Check logs with: sudo journalctl -u trade-collector -n 50"
        exit 1
    fi
fi

# Reload nginx if frontend was rebuilt
if [ "$REBUILD_FRONTEND" = true ]; then
    echo -e "${YELLOW}Reloading nginx...${NC}"
    sudo nginx -t && sudo systemctl reload nginx
    echo -e "${GREEN}Frontend deployed${NC}"
fi

echo ""
echo -e "${GREEN}======================================${NC}"
echo -e "${GREEN}       Update Complete!               ${NC}"
echo -e "${GREEN}======================================${NC}"
echo ""

# Show current status
echo "Current Status:"
echo "─────────────────"
SERVICE_STATUS=$(systemctl is-active trade-collector 2>/dev/null || echo "not-running")
if [ "$SERVICE_STATUS" = "active" ]; then
    echo -e "Service: ${GREEN}● Running${NC}"
else
    echo -e "Service: ${RED}● $SERVICE_STATUS${NC}"
fi

# Show recent logs
echo ""
echo "Recent logs:"
sudo journalctl -u trade-collector -n 5 --no-pager 2>/dev/null | tail -5

echo ""
echo "Dashboard: http://$(hostname -I | awk '{print $1}')"