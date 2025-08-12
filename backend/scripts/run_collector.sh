#!/bin/bash

# Script to run the backend with automatic restart on failure
# This ensures continuous data collection even if connection drops

while true; do
    echo "Starting trading data collector at $(date)"
    
    cd /Users/tdh/Documents/trading-app/backend
    cargo run --release
    
    echo "Collector stopped at $(date). Restarting in 5 seconds..."
    sleep 5
done