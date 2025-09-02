# TPO and Volume Profile Implementation

## Overview

This implementation adds Time Price Opportunity (TPO) and Volume Profile capabilities to the trading application backend. These market profile tools help identify key price levels, value areas, and trading patterns.

## Key Components

### 1. TPO Module (`src/math/tpo.rs`)

**Features:**
- 30-minute period tracking with letter assignments (A-Z)
- Point of Control (POC) calculation - price with most TPO periods
- Value Area calculation (70% of volume centered around POC)
- Initial Balance tracking (first hour, periods A & B)
- Daily and weekly profile management
- Automatic session reset at appropriate boundaries

**Key Data Structures:**
```rust
pub struct TpoProfile {
    pub poc_price: f64,
    pub value_area_high: f64,
    pub value_area_low: f64,
    pub initial_balance_high: f64,
    pub initial_balance_low: f64,
    pub current_period: TpoPeriod,
    // ... other fields
}
```

### 2. Volume Profile Module (`src/math/volume_profile.rs`)

**Features:**
- Volume distribution across price levels
- Volume Point of Control (highest volume price)
- Volume Value Area (70% of total volume)
- Buy/sell volume delta tracking
- High Volume Nodes (HVN) and Low Volume Nodes (LVN) identification
- Multiple aggregation periods (session, daily, weekly)

**Key Data Structures:**
```rust
pub struct VolumeProfile {
    pub poc_price: f64,
    pub value_area_high: f64,
    pub value_area_low: f64,
    pub total_volume: f64,
    pub high_volume_nodes: Vec<f64>,
    pub low_volume_nodes: Vec<f64>,
    // ... other fields
}
```

### 3. Integration with EnhancedCandlestickBuilder

The TPO and Volume Profile managers are integrated into the existing candlestick builder:

```rust
pub struct EnhancedCandlestickBuilder {
    // ... existing fields
    tpo_manager: Arc<TpoProfileManager>,
    volume_manager: Arc<VolumeProfileManager>,
}
```

**Trade Processing:**
- Every perp trade updates both TPO and Volume Profile
- Profiles are calculated in real-time with each trade
- Summary data is included in the `TotalData` structure

### 4. WebSocket Message Types

New WebSocket messages for frontend updates:

```rust
// Summary updates (frequent)
WebSocketMessage::TpoUpdate { poc, value_area_high, value_area_low, ... }
WebSocketMessage::VolumeProfileUpdate { poc, value_area_high, value_area_low, hvn, lvn, ... }

// Full profile data (periodic)
WebSocketMessage::TpoFullProfile { profile: CompactTpoProfile }
WebSocketMessage::VolumeProfileFull { profile: CompactVolumeProfile }
```

### 5. Profile Broadcaster (`src/math/profile_broadcaster.rs`)

Helper module for managing WebSocket broadcasts:
- Periodic TPO updates (every 30 minutes on period change)
- Volume Profile updates (every 5 minutes)
- Full profile data broadcasts (every 15 minutes)
- On-demand broadcasts for significant changes

## Usage Example

```rust
// Create candlestick builder with 60-second intervals
let mut builder = EnhancedCandlestickBuilder::new(60);

// Process a trade
if let Some(total_data) = builder.process_trade(
    price,
    quantity,
    is_buy,
    timestamp_ms,
    TradeType::Perp,
) {
    // Access TPO data
    println!("TPO POC: {}", total_data.tpo.poc);
    println!("TPO Value Area: {} - {}", 
        total_data.tpo.value_area_low, 
        total_data.tpo.value_area_high);
    
    // Access Volume Profile data
    println!("Volume POC: {}", total_data.volume_profile.poc);
    println!("High Volume Nodes: {:?}", total_data.volume_profile.high_volume_nodes);
}

// Get managers for advanced operations
let tpo_manager = builder.get_tpo_manager();
let volume_manager = builder.get_volume_manager();
```

## Configuration

**Tick Size:** Currently set to $0.10 for BTC/USDT
- Adjust in `EnhancedCandlestickBuilder::new()` if needed
- Smaller tick size = more granular profiles but higher memory usage

**Session Times:**
- TPO Daily: Resets at 00:00 UTC
- TPO Weekly: Resets Monday 00:00 UTC
- Volume Profile Session: 24-hour periods
- Initial Balance: First hour (periods A & B)

## Performance Characteristics

- **Memory:** O(n) where n = number of unique price levels
- **Trade Processing:** O(log n) for BTreeMap operations
- **POC Calculation:** O(n) scan through price levels
- **Value Area:** O(n) expansion from POC
- **Real-time Updates:** Sub-millisecond per trade

## Frontend Integration

The frontend will receive:

1. **Real-time Updates** via WebSocket messages
2. **Summary Data** in every `TotalData` payload
3. **Full Profiles** for detailed visualization

Frontend can use this data to:
- Display TPO charts with letter distributions
- Show Volume Profile histograms
- Highlight POC and Value Areas
- Track Initial Balance breaks
- Identify HVN/LVN for support/resistance

## Testing

Run the included tests:
```bash
cargo test tpo
cargo test volume_profile
```

## Future Enhancements

1. **Composite Profiles:** Combine multiple sessions
2. **Split Profiles:** Separate RTH/ETH sessions
3. **Migration Patterns:** Track value area migrations
4. **Profile Shapes:** Identify distribution types (normal, b-shaped, p-shaped)
5. **Delta Divergence:** Advanced order flow analysis
6. **Historical Profile Storage:** Persist profiles for backtesting