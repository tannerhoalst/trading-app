import pandas as pd
import json
import os

# Hardcode the filename for the CSV file
input_csv = "BTCUSDT-aggTrades-2025-02-23_filtered.csv"

def calc_net_delta(row):
    # If is_buyer_maker is True, subtract the quantity; otherwise, add it.
    if row['is_buyer_maker']:
        return -row['quantity']
    else:
        return row['quantity']

def generate_candlesticks_from_csv(csv_file, resample_interval='15s'):
    # Read CSV file
    df = pd.read_csv(csv_file)
    
    # Convert the 'transact_time' column from milliseconds to datetime
    df['transact_time'] = pd.to_datetime(df['transact_time'], unit='ms')
    
    # Convert price and quantity to numeric types
    df['price'] = pd.to_numeric(df['price'])
    df['quantity'] = pd.to_numeric(df['quantity'])
    
    # Ensure 'is_buyer_maker' is boolean (mapping from string if necessary)
    df['is_buyer_maker'] = df['is_buyer_maker'].astype(str).map({'True': True, 'False': False})
    
    # Calculate net_delta using a simple if statement via a helper function
    df['net_delta'] = df.apply(calc_net_delta, axis=1)
    
    # Set the datetime as the DataFrame index
    df.set_index('transact_time', inplace=True)
    
    # Resample data into candlesticks:
    # - Open, high, low, close for price.
    ohlc = df['price'].resample(resample_interval).ohlc()
    # - Sum the quantity for volume.
    volume = df['quantity'].resample(resample_interval).sum()
    # - Sum the net_delta for net_volume_delta.
    net_delta = df['net_delta'].resample(resample_interval).sum()
    # - Count the number of trades.
    trade_count = df['price'].resample(resample_interval).count()
    
    # Combine all aggregations into a single DataFrame
    candlesticks = ohlc.copy()
    candlesticks['volume'] = volume
    candlesticks['net_volume_delta'] = net_delta
    candlesticks['number_of_trades'] = trade_count
    
    return candlesticks

def export_candles_to_json(df):
    candles = []
    for timestamp, row in df.iterrows():
        # Only include intervals with valid data
        if pd.notna(row['open']):
            candle = {
                # Export the time as a Unix timestamp in seconds
                "time": int(timestamp.timestamp()),
                "open": row["open"],
                "high": row["high"],
                "low": row["low"],
                "close": row["close"],
                "volume": row["volume"],
                "net_volume_delta": row["net_volume_delta"],
                "number_of_trades": int(row["number_of_trades"])
            }
            candles.append(candle)
    return candles

def main():
    # Generate the candlestick DataFrame from the CSV file
    candlesticks = generate_candlesticks_from_csv(input_csv, resample_interval='15s')
    
    # Convert the DataFrame to a list of candlestick dictionaries
    candles = export_candles_to_json(candlesticks)
    
    # Convert the list to a formatted JSON string
    json_data = json.dumps(candles, indent=4)
    
    # Create the output filename by replacing the .csv extension with .json
    base_name = os.path.splitext(input_csv)[0]
    output_file = base_name + ".json"
    
    # Write the JSON data to the output file
    with open(output_file, "w") as f:
        f.write(json_data)
    
    print(f"Saved candlestick JSON data to {output_file}")

if __name__ == "__main__":
    main()
