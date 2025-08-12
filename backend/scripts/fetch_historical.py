#!/usr/bin/env python3
"""
Fetch historical trade data from Binance REST API to fill gaps.
This can be run to backfill missing data or get data from before your collector started.
"""

import requests
import json
import os
from datetime import datetime, timedelta
import time
import argparse

def fetch_trades(symbol='BTCUSDT', from_id=None, limit=1000):
    """Fetch trades from Binance REST API"""
    url = f"https://api.binance.com/api/v3/trades"
    params = {
        'symbol': symbol,
        'limit': limit
    }
    if from_id:
        params['fromId'] = from_id
    
    response = requests.get(url, params=params)
    if response.status_code == 200:
        return response.json()
    else:
        print(f"Error: {response.status_code} - {response.text}")
        return None

def save_trades(trades, date_str, hour):
    """Save trades to jsonl file matching Rust storage format"""
    dir_path = f"trade_data/{date_str}"
    os.makedirs(dir_path, exist_ok=True)
    
    file_path = f"{dir_path}/trades_{hour:02d}.jsonl"
    
    with open(file_path, 'a') as f:
        for trade in trades:
            stored_trade = {
                'price': float(trade['price']),
                'quantity': float(trade['qty']),
                'is_buyer_maker': trade['isBuyerMaker'],
                'timestamp': trade['time'],
                'datetime': datetime.fromtimestamp(trade['time'] / 1000).isoformat()
            }
            f.write(json.dumps(stored_trade) + '\n')
    
    return len(trades)

def fetch_historical_data(hours_back=24):
    """Fetch historical data for the specified number of hours"""
    print(f"Fetching {hours_back} hours of historical data...")
    
    total_trades = 0
    last_id = None
    
    # Calculate time range
    end_time = datetime.now()
    start_time = end_time - timedelta(hours=hours_back)
    
    print(f"Time range: {start_time} to {end_time}")
    
    while True:
        trades = fetch_trades(from_id=last_id)
        if not trades:
            break
        
        # Filter trades by time
        filtered_trades = []
        for trade in trades:
            trade_time = datetime.fromtimestamp(trade['time'] / 1000)
            if trade_time < start_time:
                continue
            if trade_time > end_time:
                print(f"Reached end time. Total trades fetched: {total_trades}")
                return total_trades
            
            filtered_trades.append(trade)
        
        if filtered_trades:
            # Group by date and hour
            for trade in filtered_trades:
                trade_time = datetime.fromtimestamp(trade['time'] / 1000)
                date_str = trade_time.strftime('%Y-%m-%d')
                hour = trade_time.hour
                
                save_trades([trade], date_str, hour)
            
            total_trades += len(filtered_trades)
            print(f"Fetched {len(filtered_trades)} trades. Total: {total_trades}")
        
        if len(trades) < 1000:
            break
        
        last_id = trades[-1]['id'] + 1
        
        # Rate limiting (Binance allows 2400 requests per minute)
        time.sleep(0.1)
    
    return total_trades

def fetch_aggregate_trades(symbol='BTCUSDT', start_time=None, end_time=None):
    """Fetch aggregate trades (more efficient for large time ranges)"""
    url = f"https://api.binance.com/api/v3/aggTrades"
    
    params = {
        'symbol': symbol,
        'limit': 1000
    }
    
    if start_time:
        params['startTime'] = int(start_time.timestamp() * 1000)
    if end_time:
        params['endTime'] = int(end_time.timestamp() * 1000)
    
    response = requests.get(url, params=params)
    if response.status_code == 200:
        return response.json()
    else:
        print(f"Error: {response.status_code} - {response.text}")
        return None

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description='Fetch historical Binance trade data')
    parser.add_argument('--hours', type=int, default=24, 
                       help='Number of hours of historical data to fetch')
    parser.add_argument('--symbol', type=str, default='BTCUSDT',
                       help='Trading symbol to fetch')
    
    args = parser.parse_args()
    
    total = fetch_historical_data(args.hours)
    print(f"\n✅ Successfully fetched {total} trades")
    print(f"Data saved to trade_data/ directory")