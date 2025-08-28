#!/bin/bash

# Script to prune all collected trading data on Raspberry Pi
# This will delete all stored trade data from the SSD

set -e  # Exit on error

# Color codes for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color

# Configuration - using SSD mount path
DATA_DIR="/mnt/ssd/trading-app/backend/trade_data"
# Backup not needed anymore

# Function to print colored messages
print_message() {
    local color=$1
    local message=$2
    echo -e "${color}${message}${NC}"
}

# Check if data directory exists
if [ ! -d "$DATA_DIR" ]; then
    print_message "$RED" "Error: Data directory not found at $DATA_DIR"
    print_message "$YELLOW" "Please ensure the trading-app is properly installed on the SSD"
    exit 1
fi

TARGET_DIR="$DATA_DIR"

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
print_message "$YELLOW" "Type 'y' to confirm deletion:"
read -r CONFIRM_DELETE

if [ "$CONFIRM_DELETE" != "y" ]; then
    print_message "$YELLOW" "❌ Deletion cancelled"
    exit 0
fi

# Stop the collector if running (only on Pi)
if systemctl is-active --quiet trading-collector 2>/dev/null; then
    print_message "$YELLOW" "\n🛑 Stopping trading-collector service..."
    sudo systemctl stop trading-collector
    SERVICE_WAS_RUNNING=true
else
    SERVICE_WAS_RUNNING=false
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

# DO NOT restart the service - let user manually start when ready
if [ "$SERVICE_WAS_RUNNING" = true ]; then
    print_message "$YELLOW" "\n⚠️  Service was stopped and will NOT be automatically restarted"
    print_message "$NC" "  To start the collector again, run:"
    print_message "$GREEN" "  sudo systemctl start trading-collector"
fi

# Summary
print_message "$GREEN" "\n✅ Data pruning complete!"
print_message "$NC" "  Data directory is now empty: $TARGET_DIR"
if [ "$SERVICE_WAS_RUNNING" = false ]; then
    print_message "$YELLOW" "\n💡 To start the collector, run:"
    print_message "$GREEN" "  sudo systemctl start trading-collector"
fi