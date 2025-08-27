#!/bin/bash

# Script to prune all collected trading data
# This will delete all stored trade data from the Raspberry Pi

set -e  # Exit on error

# Color codes for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color

# Configuration
DATA_DIR="$HOME/trading-app/backend/trade_data"
BACKUP_DIR="$HOME/trading-app-data-backup-$(date +%Y%m%d_%H%M%S)"

# Function to print colored messages
print_message() {
    local color=$1
    local message=$2
    echo -e "${color}${message}${NC}"
}

# Check if running on Pi or locally
if [ -d "$DATA_DIR" ]; then
    print_message "$GREEN" "Found local data directory: $DATA_DIR"
    TARGET_DIR="$DATA_DIR"
elif [ -n "$1" ] && [ "$1" == "--remote" ]; then
    # Remote pruning via SSH
    PI_HOST="${2:-raspberrypi.local}"
    print_message "$YELLOW" "Pruning data on remote Pi: $PI_HOST"
    
    # Check if Pi is reachable
    if ! ping -c 1 "$PI_HOST" > /dev/null 2>&1; then
        print_message "$RED" "Error: Cannot reach $PI_HOST"
        exit 1
    fi
    
    # Execute pruning on Pi
    ssh "pi@$PI_HOST" 'bash -s' < "$0"
    exit $?
else
    print_message "$RED" "Error: Data directory not found at $DATA_DIR"
    print_message "$YELLOW" "Usage: $0 [--remote [hostname]]"
    print_message "$YELLOW" "  Run without arguments to prune local data"
    print_message "$YELLOW" "  Use --remote to prune data on Raspberry Pi"
    exit 1
fi

# Show current data usage
print_message "$YELLOW" "\n📊 Current data storage status:"
if [ -d "$TARGET_DIR" ]; then
    TOTAL_SIZE=$(du -sh "$TARGET_DIR" 2>/dev/null | cut -f1)
    FILE_COUNT=$(find "$TARGET_DIR" -type f -name "*.jsonl" 2>/dev/null | wc -l)
    print_message "$NC" "  Directory: $TARGET_DIR"
    print_message "$NC" "  Total size: ${TOTAL_SIZE:-0}"
    print_message "$NC" "  Total files: ${FILE_COUNT:-0}"
    
    # Show breakdown by date
    if [ -d "$TARGET_DIR" ] && [ "$(ls -A "$TARGET_DIR" 2>/dev/null)" ]; then
        print_message "$NC" "\n  Data by date:"
        for date_dir in "$TARGET_DIR"/*; do
            if [ -d "$date_dir" ]; then
                date_name=$(basename "$date_dir")
                date_size=$(du -sh "$date_dir" 2>/dev/null | cut -f1)
                date_files=$(find "$date_dir" -type f -name "*.jsonl" 2>/dev/null | wc -l)
                print_message "$NC" "    $date_name: $date_size ($date_files files)"
            fi
        done
    fi
else
    print_message "$YELLOW" "  No data directory found"
fi

# Confirmation prompt
print_message "$RED" "\n⚠️  WARNING: This will DELETE ALL collected trading data!"
print_message "$YELLOW" "Do you want to create a backup first? (recommended) [y/N]"
read -r CREATE_BACKUP

if [[ "$CREATE_BACKUP" =~ ^[Yy]$ ]]; then
    print_message "$GREEN" "\n📦 Creating backup..."
    if [ -d "$TARGET_DIR" ] && [ "$(ls -A "$TARGET_DIR" 2>/dev/null)" ]; then
        mkdir -p "$(dirname "$BACKUP_DIR")"
        cp -r "$TARGET_DIR" "$BACKUP_DIR"
        BACKUP_SIZE=$(du -sh "$BACKUP_DIR" 2>/dev/null | cut -f1)
        print_message "$GREEN" "✅ Backup created at: $BACKUP_DIR (${BACKUP_SIZE})"
    else
        print_message "$YELLOW" "  No data to backup"
    fi
fi

# Final confirmation
print_message "$RED" "\n⚠️  Are you SURE you want to delete all trading data? [yes/NO]"
print_message "$YELLOW" "Type 'yes' to confirm deletion:"
read -r CONFIRM_DELETE

if [ "$CONFIRM_DELETE" != "yes" ]; then
    print_message "$YELLOW" "❌ Deletion cancelled"
    exit 0
fi

# Stop the collector if running (only on Pi)
if systemctl is-active --quiet trading-collector 2>/dev/null; then
    print_message "$YELLOW" "\n🛑 Stopping trading-collector service..."
    sudo systemctl stop trading-collector
    RESTART_SERVICE=true
else
    RESTART_SERVICE=false
fi

# Perform deletion
print_message "$RED" "\n🗑️  Deleting all trading data..."
if [ -d "$TARGET_DIR" ]; then
    # Delete all subdirectories but keep the main directory
    find "$TARGET_DIR" -mindepth 1 -type d -exec rm -rf {} + 2>/dev/null || true
    # Delete any remaining files in the root directory
    find "$TARGET_DIR" -maxdepth 1 -type f -delete 2>/dev/null || true
    print_message "$GREEN" "✅ All trading data has been deleted"
else
    print_message "$YELLOW" "  No data directory to delete"
fi

# Restart service if it was running
if [ "$RESTART_SERVICE" = true ]; then
    print_message "$GREEN" "\n🚀 Restarting trading-collector service..."
    sudo systemctl start trading-collector
    sleep 2
    if systemctl is-active --quiet trading-collector; then
        print_message "$GREEN" "✅ Service restarted successfully"
    else
        print_message "$RED" "❌ Failed to restart service"
        print_message "$YELLOW" "  Check logs: sudo journalctl -u trading-collector -n 50"
    fi
fi

# Summary
print_message "$GREEN" "\n✅ Data pruning complete!"
if [ -n "$BACKUP_DIR" ] && [ -d "$BACKUP_DIR" ]; then
    print_message "$NC" "  Backup location: $BACKUP_DIR"
fi
print_message "$NC" "  Data directory is now empty: $TARGET_DIR"
print_message "$YELLOW" "\n💡 The collector will start creating new data files automatically"