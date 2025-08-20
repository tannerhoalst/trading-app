#!/bin/bash

# Crypto Collector Monitoring Script
# Shows system status, trade collection stats, and recent logs

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

echo -e "${BLUE}======================================${NC}"
echo -e "${BLUE}     Crypto Collector Status          ${NC}"
echo -e "${BLUE}======================================${NC}"
echo ""

# Service Status
SERVICE_STATUS=$(systemctl is-active trade-collector 2>/dev/null || echo "not-installed")
if [ "$SERVICE_STATUS" = "active" ]; then
    echo -e "Service Status: ${GREEN}● Running${NC}"
    UPTIME=$(systemctl show trade-collector --property=ActiveEnterTimestamp | cut -d'=' -f2)
    echo -e "Uptime: Since $UPTIME"
else
    echo -e "Service Status: ${RED}● $SERVICE_STATUS${NC}"
fi

echo ""
echo -e "${BLUE}System Resources:${NC}"
echo "─────────────────────────────────────"

# CPU Temperature
TEMP=$(vcgencmd measure_temp | cut -d'=' -f2)
TEMP_NUM=$(echo $TEMP | cut -d'.' -f1)
if [ $TEMP_NUM -gt 70 ]; then
    echo -e "CPU Temp: ${RED}$TEMP${NC}"
elif [ $TEMP_NUM -gt 60 ]; then
    echo -e "CPU Temp: ${YELLOW}$TEMP${NC}"
else
    echo -e "CPU Temp: ${GREEN}$TEMP${NC}"
fi

# Memory Usage
MEM_USED=$(free -m | grep Mem | awk '{print $3}')
MEM_TOTAL=$(free -m | grep Mem | awk '{print $2}')
MEM_PERCENT=$((MEM_USED * 100 / MEM_TOTAL))
if [ $MEM_PERCENT -gt 80 ]; then
    echo -e "Memory: ${RED}${MEM_USED}/${MEM_TOTAL} MB ($MEM_PERCENT%)${NC}"
elif [ $MEM_PERCENT -gt 60 ]; then
    echo -e "Memory: ${YELLOW}${MEM_USED}/${MEM_TOTAL} MB ($MEM_PERCENT%)${NC}"
else
    echo -e "Memory: ${GREEN}${MEM_USED}/${MEM_TOTAL} MB ($MEM_PERCENT%)${NC}"
fi

# CPU Usage
CPU_USAGE=$(top -bn1 | grep "Cpu(s)" | awk '{print $2}' | cut -d'%' -f1)
echo "CPU Usage: ${CPU_USAGE}%"

# SSD Usage
if mountpoint -q /mnt/ssd; then
    SSD_USAGE=$(df -h /mnt/ssd | tail -1 | awk '{print $5}')
    SSD_USED=$(df -h /mnt/ssd | tail -1 | awk '{print $3}')
    SSD_TOTAL=$(df -h /mnt/ssd | tail -1 | awk '{print $2}')
    SSD_PERCENT=$(echo $SSD_USAGE | cut -d'%' -f1)
    if [ $SSD_PERCENT -gt 80 ]; then
        echo -e "SSD Usage: ${RED}${SSD_USED}/${SSD_TOTAL} ($SSD_USAGE)${NC}"
    elif [ $SSD_PERCENT -gt 60 ]; then
        echo -e "SSD Usage: ${YELLOW}${SSD_USED}/${SSD_TOTAL} ($SSD_USAGE)${NC}"
    else
        echo -e "SSD Usage: ${GREEN}${SSD_USED}/${SSD_TOTAL} ($SSD_USAGE)${NC}"
    fi
else
    echo -e "SSD: ${RED}Not mounted${NC}"
fi

# Network Status
echo ""
echo -e "${BLUE}Network:${NC}"
echo "─────────────────────────────────────"
# Check Binance connectivity
if curl -s --max-time 2 https://api.binance.com/api/v3/ping > /dev/null 2>&1; then
    echo -e "Binance API: ${GREEN}● Connected${NC}"
else
    echo -e "Binance API: ${RED}● Disconnected${NC}"
fi

# Show network interface and IP
IP=$(hostname -I | awk '{print $1}')
echo "Local IP: $IP"

# Trade Data Statistics
echo ""
echo -e "${BLUE}Trade Data:${NC}"
echo "─────────────────────────────────────"

TODAY=$(date +%Y-%m-%d)
DATA_DIR="/mnt/ssd/trade_data/$TODAY"

if [ -d "$DATA_DIR" ]; then
    # Count trades today
    TRADE_COUNT=$(find "$DATA_DIR" -name "*.jsonl" 2>/dev/null | xargs wc -l 2>/dev/null | tail -1 | awk '{print $1}')
    if [ -z "$TRADE_COUNT" ]; then
        TRADE_COUNT=0
    fi
    
    # Data size today
    DATA_SIZE=$(du -sh "$DATA_DIR" 2>/dev/null | cut -f1)
    if [ -z "$DATA_SIZE" ]; then
        DATA_SIZE="0"
    fi
    
    echo "Trades Today: $(printf "%'d" $TRADE_COUNT)"
    echo "Data Size Today: $DATA_SIZE"
    
    # Show latest file being written
    LATEST_FILE=$(ls -t "$DATA_DIR"/*.jsonl 2>/dev/null | head -1)
    if [ ! -z "$LATEST_FILE" ]; then
        LATEST_TIME=$(stat -c %y "$LATEST_FILE" | cut -d'.' -f1)
        echo "Latest Update: $LATEST_TIME"
    fi
else
    echo "No data collected today"
fi

# Total data size
TOTAL_SIZE=$(du -sh /mnt/ssd/trade_data 2>/dev/null | cut -f1)
if [ ! -z "$TOTAL_SIZE" ]; then
    echo "Total Data Size: $TOTAL_SIZE"
fi

# Process Information
echo ""
echo -e "${BLUE}Process Details:${NC}"
echo "─────────────────────────────────────"

if [ "$SERVICE_STATUS" = "active" ]; then
    PID=$(systemctl show trade-collector --property=MainPID | cut -d'=' -f2)
    if [ "$PID" != "0" ]; then
        # Get process info
        PROCESS_INFO=$(ps -p $PID -o %cpu,%mem,etime --no-headers 2>/dev/null)
        if [ ! -z "$PROCESS_INFO" ]; then
            CPU=$(echo $PROCESS_INFO | awk '{print $1}')
            MEM=$(echo $PROCESS_INFO | awk '{print $2}')
            ETIME=$(echo $PROCESS_INFO | awk '{print $3}')
            echo "PID: $PID"
            echo "CPU: ${CPU}%"
            echo "Memory: ${MEM}%"
            echo "Runtime: $ETIME"
        fi
    fi
    
    # Recent logs
    echo ""
    echo -e "${BLUE}Recent Logs:${NC}"
    echo "─────────────────────────────────────"
    sudo journalctl -u trade-collector -n 5 --no-pager 2>/dev/null | tail -5
else
    echo "Service not running"
fi

# Quick Actions
echo ""
echo -e "${BLUE}Quick Actions:${NC}"
echo "─────────────────────────────────────"
echo "• Start collector:   sudo systemctl start trade-collector"
echo "• Stop collector:    sudo systemctl stop trade-collector"
echo "• View logs:         sudo journalctl -u trade-collector -f"
echo "• Update code:       ~/update_collector.sh"
echo "• Dashboard:         http://$IP"

echo ""