import pandas as pd
import os

# Home / data / futures / um / daily / aggTrades / BTCUSDT /
input_file = 'BTCUSDT-aggTrades-2025-02-23.csv'

# Create the output file name by adding "_filtered" before the file extension
base, ext = os.path.splitext(input_file)
output_file = f"{base}_filtered{ext}"

# Define the columns to keep
columns_to_keep = ['price', 'quantity', 'transact_time', 'is_buyer_maker']

# Read the CSV, keeping only the necessary columns
df = pd.read_csv(input_file, usecols=columns_to_keep)

# Write the filtered DataFrame to the new CSV file
df.to_csv(output_file, index=False)

print(f"Filtered CSV saved as {output_file}")
