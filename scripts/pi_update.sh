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

# Check if backend needs to be rebuilt
REBUILD_BACKEND=false

# Check for backend changes
if git diff --name-only ${OLD_COMMIT}..${NEW_COMMIT} 2>/dev/null | grep -q "^backend/"; then
    REBUILD_BACKEND=true
fi

# If can't determine from git diff, ask user
if [ "$OLD_COMMIT" = "$NEW_COMMIT" ] || [ "$OLD_COMMIT" = "unknown" ]; then
    read -p "Rebuild backend? (y/n) " -n 1 -r
    echo
    if [[ $REPLY =~ ^[Yy]$ ]]; then
        REBUILD_BACKEND=true
    else
        echo "No changes to apply."
        exit 0
    fi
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

# Frontend is not built on Pi - it runs on development machine

# Restart service if backend was rebuilt
if [ "$REBUILD_BACKEND" = true ]; then
    # Check if systemd service exists
    if systemctl list-units --full -all | grep -Fq "trade-collector.service"; then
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
    else
        # No systemd service, handle direct process
        echo -e "${YELLOW}Restarting backend process...${NC}"
        
        # Find and kill existing backend process
        OLD_PID=$(pgrep -f "/mnt/ssd/cargo-target/release/backend" | head -1)
        if [ ! -z "$OLD_PID" ]; then
            echo -e "${YELLOW}Stopping old backend (PID: $OLD_PID)...${NC}"
            kill $OLD_PID 2>/dev/null || sudo kill $OLD_PID 2>/dev/null
            sleep 2
            # Force kill if still running
            if kill -0 $OLD_PID 2>/dev/null; then
                echo -e "${YELLOW}Force stopping backend...${NC}"
                kill -9 $OLD_PID 2>/dev/null || sudo kill -9 $OLD_PID 2>/dev/null
            fi
        fi
        
        # Start new backend
        echo -e "${YELLOW}Starting new backend...${NC}"
        cd /mnt/ssd/trading-app/backend
        
        # Create log directory if it doesn't exist
        mkdir -p /mnt/ssd/trading-app/logs
        
        # Start backend in background with logging
        nohup /mnt/ssd/cargo-target/release/backend > /mnt/ssd/trading-app/logs/backend.log 2>&1 &
        NEW_PID=$!
        
        # Wait a moment for it to start
        sleep 3
        
        # Check if it's running
        if kill -0 $NEW_PID 2>/dev/null; then
            echo -e "${GREEN}Backend started successfully (PID: $NEW_PID)${NC}"
            echo -e "${GREEN}Logs: /mnt/ssd/trading-app/logs/backend.log${NC}"
        else
            echo -e "${RED}Failed to start backend${NC}"
            echo "Check logs at: /mnt/ssd/trading-app/logs/backend.log"
            tail -20 /mnt/ssd/trading-app/logs/backend.log
            exit 1
        fi
        
        cd ..
    fi
fi

# No nginx reload needed - frontend runs on development machine

echo ""
echo -e "${GREEN}======================================${NC}"
echo -e "${GREEN}       Update Complete!               ${NC}"
echo -e "${GREEN}======================================${NC}"
echo ""

# Always ensure backend is running after update
echo -e "${YELLOW}Checking backend status...${NC}"

# Check for systemd service first
if systemctl list-units --full -all | grep -Fq "trade-collector.service"; then
    SERVICE_STATUS=$(systemctl is-active trade-collector 2>/dev/null || echo "not-running")
    if [ "$SERVICE_STATUS" != "active" ]; then
        echo -e "${YELLOW}Service not running, starting it...${NC}"
        sudo systemctl start trade-collector
        sleep 2
        SERVICE_STATUS=$(systemctl is-active trade-collector 2>/dev/null || echo "not-running")
    fi
    
    if [ "$SERVICE_STATUS" = "active" ]; then
        echo -e "Service: ${GREEN}● Running (systemd)${NC}"
    else
        echo -e "Service: ${RED}● $SERVICE_STATUS${NC}"
    fi
    # Show recent logs
    echo ""
    echo "Recent logs:"
    sudo journalctl -u trade-collector -n 5 --no-pager 2>/dev/null | tail -5
else
    # Check for direct process
    BACKEND_PID=$(pgrep -f "/mnt/ssd/cargo-target/release/backend" | head -1)
    if [ -z "$BACKEND_PID" ]; then
        echo -e "${YELLOW}Backend not running, starting it...${NC}"
        
        # Create log directory if it doesn't exist
        mkdir -p /mnt/ssd/trading-app/logs
        
        # Start backend
        cd /mnt/ssd/trading-app/backend
        nohup /mnt/ssd/cargo-target/release/backend > /mnt/ssd/trading-app/logs/backend.log 2>&1 &
        NEW_PID=$!
        sleep 3
        
        # Check if it's running
        if kill -0 $NEW_PID 2>/dev/null; then
            echo -e "${GREEN}Backend started successfully (PID: $NEW_PID)${NC}"
            BACKEND_PID=$NEW_PID
        else
            echo -e "${RED}Failed to start backend${NC}"
            echo "Check logs at: /mnt/ssd/trading-app/logs/backend.log"
            tail -20 /mnt/ssd/trading-app/logs/backend.log
        fi
        cd ..
    fi
    
    if [ ! -z "$BACKEND_PID" ]; then
        echo -e "Backend: ${GREEN}● Running (PID: $BACKEND_PID)${NC}"
        # Show recent logs if log file exists
        if [ -f "/mnt/ssd/trading-app/logs/backend.log" ]; then
            echo ""
            echo "Recent logs:"
            tail -5 /mnt/ssd/trading-app/logs/backend.log
        fi
    else
        echo -e "Backend: ${RED}● Not running${NC}"
    fi
fi

echo ""
echo "Current Status:"
echo "─────────────────"

echo ""
echo "Backend API: http://$(hostname -I | awk '{print $1}'):3000"
echo "WebSocket: ws://$(hostname -I | awk '{print $1}'):3001/ws"
