#!/bin/bash

# Efficient rsync-based sync from Raspberry Pi
# This is faster for large amounts of historical data

PI_HOST="${1:-raspberrypi.local}"
PI_USER="${2:-pi}"
LOCAL_DIR="./trade_data"

echo "🔄 Syncing data from $PI_USER@$PI_HOST..."

# Create local directory if it doesn't exist
mkdir -p "$LOCAL_DIR"

# Rsync with compression and progress
rsync -avz --progress \
    "$PI_USER@$PI_HOST:~/trading-app/backend/trade_data/" \
    "$LOCAL_DIR/"

echo "✅ Sync complete!"

# Optional: Show summary
echo ""
echo "📊 Data Summary:"
find "$LOCAL_DIR" -name "*.jsonl" | wc -l | xargs echo "Total files:"
du -sh "$LOCAL_DIR" | xargs echo "Total size:"

# Latest data
LATEST_FILE=$(find "$LOCAL_DIR" -name "*.jsonl" -type f -exec stat -f "%m %N" {} \; | sort -n | tail -1 | cut -d' ' -f2-)
if [ -n "$LATEST_FILE" ]; then
    echo "Latest file: $LATEST_FILE"
    tail -1 "$LATEST_FILE" | jq '.datetime' 2>/dev/null | xargs echo "Latest trade time:"
fi