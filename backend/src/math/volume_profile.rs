#![cfg(feature = "quant-lab")]
use parking_lot::RwLock;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Aggregation period for volume profile
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[allow(dead_code)]
pub enum AggregationPeriod {
    Session,     // Trading session (e.g., 24 hours)
    Day,         // Calendar day
    Week,        // Calendar week
    Month,       // Calendar month
    Custom(u64), // Custom period in milliseconds
}

/// Volume node representing volume at a specific price level
#[derive(Debug, Clone, Serialize)]
pub struct VolumeNode {
    pub price: f64,
    pub total_volume: f64,
    pub buy_volume: f64,
    pub sell_volume: f64,
    pub delta: f64, // buy_volume - sell_volume
    pub trades: u64,
    pub is_poc: bool, // Point of Control (highest volume)
    pub in_value_area: bool,
}

impl VolumeNode {
    pub fn new(price: f64) -> Self {
        Self {
            price,
            total_volume: 0.0,
            buy_volume: 0.0,
            sell_volume: 0.0,
            delta: 0.0,
            trades: 0,
            is_poc: false,
            in_value_area: false,
        }
    }

    pub fn add_trade(&mut self, volume: f64, is_buy: bool) {
        self.total_volume += volume;
        if is_buy {
            self.buy_volume += volume;
        } else {
            self.sell_volume += volume;
        }
        self.delta = self.buy_volume - self.sell_volume;
        self.trades += 1;
    }
}

/// Volume Profile for analyzing volume distribution across price levels
#[derive(Debug, Clone, Serialize)]
pub struct VolumeProfile {
    pub period_start: u64,
    pub period_end: u64,
    pub aggregation: AggregationPeriod,
    pub nodes: BTreeMap<i64, VolumeNode>, // Price in cents as key
    pub poc_price: f64,                   // Point of Control
    pub value_area_high: f64,
    pub value_area_low: f64,
    pub total_volume: f64,
    pub total_buy_volume: f64,
    pub total_sell_volume: f64,
    pub tick_size: f64,
    pub high_volume_nodes: Vec<f64>, // HVN - High Volume Nodes
    pub low_volume_nodes: Vec<f64>,  // LVN - Low Volume Nodes
}

impl VolumeProfile {
    pub fn new(period_start: u64, aggregation: AggregationPeriod, tick_size: f64) -> Self {
        let period_end = match aggregation {
            AggregationPeriod::Session | AggregationPeriod::Day => {
                period_start + (24 * 60 * 60 * 1000)
            }
            AggregationPeriod::Week => period_start + (7 * 24 * 60 * 60 * 1000),
            AggregationPeriod::Month => period_start + (30 * 24 * 60 * 60 * 1000),
            AggregationPeriod::Custom(ms) => period_start + ms,
        };

        Self {
            period_start,
            period_end,
            aggregation,
            nodes: BTreeMap::new(),
            poc_price: 0.0,
            value_area_high: 0.0,
            value_area_low: 0.0,
            total_volume: 0.0,
            total_buy_volume: 0.0,
            total_sell_volume: 0.0,
            tick_size,
            high_volume_nodes: Vec::new(),
            low_volume_nodes: Vec::new(),
        }
    }

    /// Normalize price to tick level
    fn normalize_price(&self, price: f64) -> i64 {
        ((price / self.tick_size).round() * self.tick_size * 100.0) as i64
    }

    /// Add a trade to the volume profile
    /// Returns true if POC changed significantly
    pub fn add_trade(&mut self, price: f64, volume: f64, is_buy: bool, _timestamp_ms: u64) -> bool {
        let old_poc = self.poc_price;
        let normalized_price = self.normalize_price(price);

        // Update or create volume node
        let node = self
            .nodes
            .entry(normalized_price)
            .or_insert_with(|| VolumeNode::new((normalized_price as f64) / 100.0));

        node.add_trade(volume, is_buy);

        // Update totals
        self.total_volume += volume;
        if is_buy {
            self.total_buy_volume += volume;
        } else {
            self.total_sell_volume += volume;
        }

        // Recalculate POC, Value Area, and HVN/LVN
        self.calculate_poc_and_value_area();
        self.identify_hvn_lvn();

        // Check if POC changed significantly (more than 0.1%)
        if old_poc > 0.0 {
            (old_poc - self.poc_price).abs() > old_poc * 0.001
        } else {
            false
        }
    }

    /// Calculate Point of Control and Value Area
    fn calculate_poc_and_value_area(&mut self) {
        if self.nodes.is_empty() {
            return;
        }

        // Reset all flags
        for node in self.nodes.values_mut() {
            node.is_poc = false;
            node.in_value_area = false;
        }

        // Find POC (price with highest volume)
        let mut max_volume = 0.0;
        let mut poc_key = 0i64;

        for (&price_key, node) in &self.nodes {
            if node.total_volume > max_volume {
                max_volume = node.total_volume;
                poc_key = price_key;
            }
        }

        self.poc_price = (poc_key as f64) / 100.0;
        if let Some(poc_node) = self.nodes.get_mut(&poc_key) {
            poc_node.is_poc = true;
        }

        // Calculate Value Area (70% of total volume)
        let target_volume = self.total_volume * 0.7;
        let mut va_volume = 0.0;
        let mut va_high_key = poc_key;
        let mut va_low_key = poc_key;

        // Start with POC volume
        if let Some(poc_node) = self.nodes.get(&poc_key) {
            va_volume = poc_node.total_volume;
        }

        // Expand outward from POC, comparing volume at each level
        while va_volume < target_volume {
            let mut next_high_volume = 0.0;
            let mut next_low_volume = 0.0;
            let mut next_high_key = None;
            let mut next_low_key = None;

            // Find next higher price level
            for (&key, node) in &self.nodes {
                if key > va_high_key {
                    if next_high_key.is_none() || key < next_high_key.unwrap() {
                        next_high_key = Some(key);
                        next_high_volume = node.total_volume;
                    }
                }
            }

            // Find next lower price level
            for (&key, node) in &self.nodes {
                if key < va_low_key {
                    if next_low_key.is_none() || key > next_low_key.unwrap() {
                        next_low_key = Some(key);
                        next_low_volume = node.total_volume;
                    }
                }
            }

            // Add the side with more volume first
            if next_high_volume > next_low_volume && next_high_key.is_some() {
                va_volume += next_high_volume;
                va_high_key = next_high_key.unwrap();
            } else if next_low_key.is_some() {
                va_volume += next_low_volume;
                va_low_key = next_low_key.unwrap();
            } else if next_high_key.is_some() {
                va_volume += next_high_volume;
                va_high_key = next_high_key.unwrap();
            } else {
                break; // No more levels to add
            }
        }

        self.value_area_high = (va_high_key as f64) / 100.0;
        self.value_area_low = (va_low_key as f64) / 100.0;

        // Mark all nodes in value area
        for (&key, node) in &mut self.nodes {
            if key >= va_low_key && key <= va_high_key {
                node.in_value_area = true;
            }
        }
    }

    /// Identify High Volume Nodes (HVN) and Low Volume Nodes (LVN)
    fn identify_hvn_lvn(&mut self) {
        if self.nodes.len() < 3 {
            return;
        }

        self.high_volume_nodes.clear();
        self.low_volume_nodes.clear();

        // Calculate average volume
        let avg_volume = self.total_volume / self.nodes.len() as f64;
        let hvn_threshold = avg_volume * 1.5; // 150% of average
        let lvn_threshold = avg_volume * 0.5; // 50% of average

        // Identify HVN and LVN
        for node in self.nodes.values() {
            if node.total_volume > hvn_threshold {
                self.high_volume_nodes.push(node.price);
            } else if node.total_volume < lvn_threshold {
                self.low_volume_nodes.push(node.price);
            }
        }
    }

    /// Get delta profile (buy volume - sell volume at each level)
    pub fn get_delta_profile(&self) -> Vec<(f64, f64)> {
        self.nodes
            .values()
            .map(|node| (node.price, node.delta))
            .collect()
    }

    /// Get cumulative delta from bottom to top
    pub fn get_cumulative_delta(&self) -> Vec<(f64, f64)> {
        let mut cumulative = 0.0;
        self.nodes
            .values()
            .map(|node| {
                cumulative += node.delta;
                (node.price, cumulative)
            })
            .collect()
    }

    /// Get a compact representation for WebSocket transmission
    pub fn to_compact(&self) -> CompactVolumeProfile {
        CompactVolumeProfile {
            poc: self.poc_price,
            vah: self.value_area_high,
            val: self.value_area_low,
            hvn: self.high_volume_nodes.clone(),
            lvn: self.low_volume_nodes.clone(),
            nodes: self
                .nodes
                .values()
                .filter(|n| n.total_volume > 0.0)
                .map(|n| CompactVolumeNode {
                    p: n.price,
                    v: n.total_volume,
                    d: n.delta,
                })
                .collect(),
        }
    }
}

/// Compact volume profile for efficient WebSocket transmission
#[derive(Debug, Clone, Serialize)]
pub struct CompactVolumeProfile {
    pub poc: f64,      // Point of Control
    pub vah: f64,      // Value Area High
    pub val: f64,      // Value Area Low
    pub hvn: Vec<f64>, // High Volume Nodes
    pub lvn: Vec<f64>, // Low Volume Nodes
    pub nodes: Vec<CompactVolumeNode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompactVolumeNode {
    pub p: f64, // price
    pub v: f64, // volume
    pub d: f64, // delta
}

/// Manager for multiple volume profiles with different aggregation periods
#[derive(Debug)]
pub struct VolumeProfileManager {
    pub session_profile: Arc<RwLock<VolumeProfile>>,
    pub daily_profile: Arc<RwLock<VolumeProfile>>,
    pub weekly_profile: Arc<RwLock<VolumeProfile>>,
    pub monthly_profile: Arc<RwLock<VolumeProfile>>,
    pub custom_profile: Arc<RwLock<VolumeProfile>>, // 4-hour profile for scalping
    pub tick_size: f64,
}

impl VolumeProfileManager {
    pub fn new(tick_size: f64) -> Self {
        let now = Self::current_time_ms();
        let session_start = Self::get_session_start(now);
        let daily_start = Self::get_daily_start(now);
        let weekly_start = Self::get_weekly_start(now);
        let monthly_start = Self::get_monthly_start(now);
        let custom_start = now - (4 * 60 * 60 * 1000); // 4 hours ago

        Self {
            session_profile: Arc::new(RwLock::new(VolumeProfile::new(
                session_start,
                AggregationPeriod::Session,
                tick_size,
            ))),
            daily_profile: Arc::new(RwLock::new(VolumeProfile::new(
                daily_start,
                AggregationPeriod::Day,
                tick_size,
            ))),
            weekly_profile: Arc::new(RwLock::new(VolumeProfile::new(
                weekly_start,
                AggregationPeriod::Week,
                tick_size,
            ))),
            monthly_profile: Arc::new(RwLock::new(VolumeProfile::new(
                monthly_start,
                AggregationPeriod::Month,
                tick_size,
            ))),
            custom_profile: Arc::new(RwLock::new(VolumeProfile::new(
                custom_start,
                AggregationPeriod::Custom(4 * 60 * 60 * 1000),
                tick_size,
            ))),
            tick_size,
        }
    }

    /// Get the start of the current month in milliseconds
    fn get_monthly_start(timestamp_ms: u64) -> u64 {
        use chrono::{Datelike, TimeZone, Timelike, Utc};
        let dt = Utc.timestamp_millis_opt(timestamp_ms as i64).unwrap();
        let start = dt
            .with_day(1)
            .unwrap()
            .with_hour(0)
            .unwrap()
            .with_minute(0)
            .unwrap()
            .with_second(0)
            .unwrap()
            .with_nanosecond(0)
            .unwrap();
        start.timestamp_millis() as u64
    }

    /// Process a new trade
    /// Returns true if POC or value area changed significantly
    pub fn process_trade(&self, price: f64, volume: f64, is_buy: bool, timestamp_ms: u64) -> bool {
        let mut significant_change = false;

        // Update session profile (resets every 24 hours)
        let session_start = Self::get_session_start(timestamp_ms);
        {
            let mut session = self.session_profile.write();
            if session.period_start != session_start {
                *session =
                    VolumeProfile::new(session_start, AggregationPeriod::Session, self.tick_size);
            }
            if session.add_trade(price, volume, is_buy, timestamp_ms) {
                significant_change = true;
            }
        }

        // Update daily profile
        let daily_start = Self::get_daily_start(timestamp_ms);
        {
            let mut daily = self.daily_profile.write();
            if daily.period_start != daily_start {
                *daily = VolumeProfile::new(daily_start, AggregationPeriod::Day, self.tick_size);
            }
            // We don't track daily changes for broadcasts
            let _ = daily.add_trade(price, volume, is_buy, timestamp_ms);
        }

        // Update weekly profile
        let weekly_start = Self::get_weekly_start(timestamp_ms);
        {
            let mut weekly = self.weekly_profile.write();
            if weekly.period_start != weekly_start {
                *weekly = VolumeProfile::new(weekly_start, AggregationPeriod::Week, self.tick_size);
            }
            let _ = weekly.add_trade(price, volume, is_buy, timestamp_ms);
        }

        // Update monthly profile
        let monthly_start = Self::get_monthly_start(timestamp_ms);
        {
            let mut monthly = self.monthly_profile.write();
            if monthly.period_start != monthly_start {
                *monthly =
                    VolumeProfile::new(monthly_start, AggregationPeriod::Month, self.tick_size);
            }
            let _ = monthly.add_trade(price, volume, is_buy, timestamp_ms);
        }

        // Update custom 4-hour profile
        let custom_start = (timestamp_ms / (4 * 60 * 60 * 1000)) * (4 * 60 * 60 * 1000);
        {
            let mut custom = self.custom_profile.write();
            if custom.period_start != custom_start {
                *custom = VolumeProfile::new(
                    custom_start,
                    AggregationPeriod::Custom(4 * 60 * 60 * 1000),
                    self.tick_size,
                );
            }
            let _ = custom.add_trade(price, volume, is_buy, timestamp_ms);
        }

        significant_change
    }

    /// Get session start (e.g., 00:00 UTC for crypto)
    fn get_session_start(timestamp_ms: u64) -> u64 {
        (timestamp_ms / (24 * 60 * 60 * 1000)) * (24 * 60 * 60 * 1000)
    }

    /// Get daily start
    fn get_daily_start(timestamp_ms: u64) -> u64 {
        Self::get_session_start(timestamp_ms)
    }

    /// Get weekly start (Monday 00:00 UTC)
    fn get_weekly_start(timestamp_ms: u64) -> u64 {
        use chrono::{Datelike, TimeZone, Utc, Weekday};

        let dt = Utc.timestamp_millis_opt(timestamp_ms as i64).unwrap();
        let days_since_monday = match dt.weekday() {
            Weekday::Mon => 0,
            Weekday::Tue => 1,
            Weekday::Wed => 2,
            Weekday::Thu => 3,
            Weekday::Fri => 4,
            Weekday::Sat => 5,
            Weekday::Sun => 6,
        };

        let monday_start = dt
            .date_naive()
            .checked_sub_signed(chrono::Duration::days(days_since_monday))
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();

        Utc.from_utc_datetime(&monday_start).timestamp_millis() as u64
    }

    fn current_time_ms() -> u64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_volume_profile_poc() {
        let mut profile = VolumeProfile::new(0, AggregationPeriod::Day, 0.1);

        // Add trades
        profile.add_trade(100.0, 100.0, true, 1000);
        profile.add_trade(100.1, 200.0, false, 2000);
        profile.add_trade(100.2, 150.0, true, 3000);
        profile.add_trade(100.1, 50.0, true, 4000);

        // POC should be 100.1 (highest volume: 250)
        assert_eq!(profile.poc_price, 100.1);
        assert_eq!(profile.total_volume, 500.0);
    }

    #[test]
    fn test_volume_delta() {
        let mut profile = VolumeProfile::new(0, AggregationPeriod::Day, 0.1);

        profile.add_trade(100.0, 100.0, true, 1000);
        profile.add_trade(100.0, 50.0, false, 2000);

        let node = profile.nodes.values().next().unwrap();
        assert_eq!(node.delta, 50.0); // 100 buy - 50 sell
        assert_eq!(node.buy_volume, 100.0);
        assert_eq!(node.sell_volume, 50.0);
    }
}
