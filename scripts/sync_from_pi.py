#!/usr/bin/env python3
"""
Sync trading data from your Raspberry Pi to local machine
"""

import requests
import json
import os
from datetime import datetime, timedelta
import argparse
import time

class PiDataSync:
    def __init__(self, pi_address, local_data_dir="trade_data"):
        self.pi_url = f"http://{pi_address}:3001"
        self.local_data_dir = local_data_dir
        os.makedirs(local_data_dir, exist_ok=True)
    
    def check_connection(self):
        """Check if Pi is reachable"""
        try:
            response = requests.get(f"{self.pi_url}/api/status", timeout=5)
            if response.status_code == 200:
                data = response.json()
                print(f"✅ Connected to Pi")
                print(f"   Status: {data['status']}")
                print(f"   Trades today: {data['total_trades_today']}")
                print(f"   Latest trade: {data.get('latest_trade_time', 'N/A')}")
                return True
        except Exception as e:
            print(f"❌ Cannot connect to Pi: {e}")
            return False
    
    def sync_today(self):
        """Sync today's data"""
        print("Syncing today's data...")
        response = requests.get(f"{self.pi_url}/api/trades/today")
        if response.status_code == 200:
            data = response.json()
            self.save_trades(data['trades'], datetime.now().strftime("%Y-%m-%d"))
            print(f"✅ Synced {data['count']} trades from today")
    
    def sync_date(self, date_str):
        """Sync specific date"""
        print(f"Syncing {date_str}...")
        response = requests.get(f"{self.pi_url}/api/trades/date/{date_str}")
        if response.status_code == 200:
            data = response.json()
            self.save_trades(data['trades'], date_str)
            print(f"✅ Synced {data['count']} trades from {date_str}")
    
    def sync_range(self, start_date, end_date):
        """Sync date range"""
        print(f"Syncing from {start_date} to {end_date}...")
        response = requests.get(
            f"{self.pi_url}/api/trades/range",
            params={"start": start_date, "end": end_date}
        )
        if response.status_code == 200:
            data = response.json()
            # Group by date and save
            trades_by_date = {}
            for trade in data['trades']:
                date = trade['datetime'][:10]
                if date not in trades_by_date:
                    trades_by_date[date] = []
                trades_by_date[date].append(trade)
            
            for date, trades in trades_by_date.items():
                self.save_trades(trades, date)
            
            print(f"✅ Synced {data['count']} trades total")
    
    def save_trades(self, trades, date_str):
        """Save trades to local storage matching Pi format"""
        if not trades:
            return
        
        dir_path = f"{self.local_data_dir}/{date_str}"
        os.makedirs(dir_path, exist_ok=True)
        
        # Group by hour
        trades_by_hour = {}
        for trade in trades:
            dt = datetime.fromisoformat(trade['datetime'].replace('Z', '+00:00'))
            hour = dt.hour
            if hour not in trades_by_hour:
                trades_by_hour[hour] = []
            trades_by_hour[hour].append(trade)
        
        for hour, hour_trades in trades_by_hour.items():
            file_path = f"{dir_path}/trades_{hour:02d}.jsonl"
            with open(file_path, 'w') as f:
                for trade in hour_trades:
                    f.write(json.dumps(trade) + '\n')
    
    def continuous_sync(self, interval=60):
        """Continuously sync new data"""
        print(f"Starting continuous sync (every {interval} seconds)...")
        last_sync = datetime.now()
        
        while True:
            try:
                self.sync_today()
                print(f"Next sync in {interval} seconds... (Ctrl+C to stop)")
                time.sleep(interval)
            except KeyboardInterrupt:
                print("\n👋 Sync stopped")
                break
            except Exception as e:
                print(f"Error during sync: {e}")
                time.sleep(interval)

def discover_pi():
    """Try to discover Pi on local network"""
    import socket
    
    print("🔍 Searching for Raspberry Pi...")
    
    # Try common Pi hostnames
    for hostname in ['raspberrypi.local', 'raspberrypi']:
        try:
            ip = socket.gethostbyname(hostname)
            print(f"Found Pi at: {ip} ({hostname})")
            return ip
        except:
            continue
    
    return None

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description='Sync data from Raspberry Pi')
    parser.add_argument('--pi', type=str, help='Pi IP address or hostname')
    parser.add_argument('--discover', action='store_true', help='Auto-discover Pi on network')
    parser.add_argument('--today', action='store_true', help='Sync today\'s data')
    parser.add_argument('--date', type=str, help='Sync specific date (YYYY-MM-DD)')
    parser.add_argument('--range', nargs=2, metavar=('START', 'END'), 
                       help='Sync date range')
    parser.add_argument('--continuous', type=int, metavar='SECONDS',
                       help='Continuously sync every N seconds')
    
    args = parser.parse_args()
    
    # Find Pi address
    pi_address = args.pi
    if args.discover or not pi_address:
        discovered = discover_pi()
        if discovered:
            pi_address = discovered
        else:
            print("Could not find Pi. Please specify with --pi IP_ADDRESS")
            exit(1)
    
    # Create sync client
    sync = PiDataSync(pi_address)
    
    if not sync.check_connection():
        exit(1)
    
    # Execute requested sync
    if args.continuous:
        sync.continuous_sync(args.continuous)
    elif args.today:
        sync.sync_today()
    elif args.date:
        sync.sync_date(args.date)
    elif args.range:
        sync.sync_range(args.range[0], args.range[1])
    else:
        # Default: sync today
        sync.sync_today()