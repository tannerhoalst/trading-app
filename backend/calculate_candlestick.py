import pandas as pd
import json
import os

def calc_net_delta(row, quantity_col, maker_flag_col):
    # If maker flag is True, subtract the quantity; otherwise, add it.
    return -row[quantity_col] if row[maker_flag_col] else row[quantity_col]

def generate_perp_candlesticks(csv_file, resample_interval='15s'):
    # Read the perp trades CSV file.
    # Expected columns: id,price,qty,quote_qty,time,is_buyer_maker
    df = pd.read_csv(csv_file)
    
    # Convert the 'time' column from milliseconds to datetime.
    df['time'] = pd.to_datetime(df['time'], unit='ms')
    
    # Convert 'price', 'qty', and 'quote_qty' to numeric.
    df['price'] = pd.to_numeric(df['price'])
    df['qty'] = pd.to_numeric(df['qty'])
    df['quote_qty'] = pd.to_numeric(df['quote_qty'])
    
    # Map 'is_buyer_maker' to boolean.
    df['is_buyer_maker'] = df['is_buyer_maker'].astype(str).str.lower().map({'true': True, 'false': False})
    
    # Calculate net delta for each trade.
    df['net_delta'] = df.apply(lambda row: calc_net_delta(row, 'qty', 'is_buyer_maker'), axis=1)
    
    # Set the datetime as the index.
    df.set_index('time', inplace=True)
    
    # Resample to calculate candlestick fields.
    ohlc = df['price'].resample(resample_interval).ohlc()
    # Use quote_qty for USD volume.
    perp_volume = df['quote_qty'].resample(resample_interval).sum()
    perp_net_delta = df['net_delta'].resample(resample_interval).sum()
    trade_count = df['price'].resample(resample_interval).count()
    
    # Combine into a candlestick DataFrame.
    candlesticks = ohlc.copy()
    candlesticks['perp_volume'] = perp_volume
    candlesticks['perp_net_volume_delta'] = perp_net_delta
    candlesticks['number_of_trades'] = trade_count
    
    return candlesticks

def generate_spot_net_delta(csv_file, resample_interval='15s'):
    # Expected columns for the trade-formatted spot CSV:
    # trade Id, price, qty, quoteQty, time, isBuyerMaker, isBestMatch
    columns = ["trade Id", "price", "qty", "quoteQty", "time", "isBuyerMaker", "isBestMatch"]
    # Read the CSV file without a header, assigning the column names.
    df = pd.read_csv(csv_file, header=None, names=columns)
    
    # Convert the 'time' column from microseconds to datetime.
    df['time'] = pd.to_datetime(df['time'], unit='us')
    
    # Convert 'price' and 'qty' to numeric.
    df['price'] = pd.to_numeric(df['price'])
    df['qty'] = pd.to_numeric(df['qty'])
    
    # Map 'isBuyerMaker' to boolean.
    df['isBuyerMaker'] = df['isBuyerMaker'].astype(str).str.lower().map({'true': True, 'false': False})
    
    # Calculate net delta for spot trades.
    df['net_delta'] = df.apply(lambda row: calc_net_delta(row, 'qty', 'isBuyerMaker'), axis=1)
    
    # Compute USD volume as price * qty.
    df['volume_usd'] = df['price'] * df['qty']
    
    # Set the datetime as the index.
    df.set_index('time', inplace=True)
    
    # Resample and sum the net delta and USD volume.
    spot_net_delta = df['net_delta'].resample(resample_interval).sum()
    spot_volume = df['volume_usd'].resample(resample_interval).sum()
    
    # Return as a DataFrame with two columns.
    spot_df = pd.DataFrame({
        'spot_net_volume_delta': spot_net_delta,
        'spot_volume': spot_volume
    })
    return spot_df

def export_candles_to_json(df, output_file):
    candles = []
    for timestamp, row in df.iterrows():
        # Only export intervals with valid candlestick data.
        if pd.notna(row['open']):
            candle = {
                "time": int(timestamp.timestamp()),
                "open": row["open"],
                "high": row["high"],
                "low": row["low"],
                "close": row["close"],
                "perp_volume": row.get("perp_volume", 0),
                "perp_net_volume_delta": row.get("perp_net_volume_delta", 0),
                "spot_volume": row.get("spot_volume", 0),
                "spot_net_volume_delta": row.get("spot_net_volume_delta", 0),
                "number_of_trades": int(row["number_of_trades"])
            }
            candles.append(candle)
    
    with open(output_file, "w") as f:
        json.dump(candles, f, indent=4)
    print(f"Saved candlestick JSON data to {output_file}")

def main():
    # List of dates to process.
    dates = ["2025-03-17", "2025-03-18", "2025-03-19"]
    resample_interval = '15s'
    
    # Container for all candlesticks across the dates.
    all_candlesticks = pd.DataFrame()
    
    for date in dates:
        # Construct file names based on the date.
        perp_file = f"BTCUSDT-perp-trades-{date}.csv"
        spot_file = f"BTCUSDT-spot-trades-{date}.csv"
        print(f"Processing files: {perp_file} and {spot_file}")
        
        # Generate candlesticks from the perp trades CSV.
        perp_candles = generate_perp_candlesticks(perp_file, resample_interval)
        
        # Generate spot trade data (net delta and USD volume).
        spot_data = generate_spot_net_delta(spot_file, resample_interval)
        
        # Merge spot data into the perp candlesticks based on the resampled time index.
        candlesticks = perp_candles.join(spot_data, how='outer')
        candlesticks['spot_net_volume_delta'] = candlesticks['spot_net_volume_delta'].fillna(0)
        candlesticks['spot_volume'] = candlesticks['spot_volume'].fillna(0)
        
        # Concatenate the current day's candlesticks with the overall DataFrame.
        all_candlesticks = pd.concat([all_candlesticks, candlesticks])
    
    # Sort by datetime index.
    all_candlesticks.sort_index(inplace=True)
    
    # Define the output JSON filename.
    output_file = "BTCUSDT-candlesticks-2025-03-17-19.json"
    
    # Export the merged candlestick data to JSON.
    export_candles_to_json(all_candlesticks, output_file)

if __name__ == "__main__":
    main()
