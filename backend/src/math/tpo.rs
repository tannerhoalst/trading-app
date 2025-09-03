use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use parking_lot::RwLock;

/// Represents a single Time Price Opportunity period (30 minutes)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct TpoPeriod {
    pub letter: char,
    pub start_time: u64,
    pub end_time: u64,
}

impl TpoPeriod {
    /// Create a new TPO period from a timestamp
    pub fn from_timestamp(timestamp_ms: u64) -> Self {
        // Calculate the 30-minute period index for the day (0-47)
        let ms_since_midnight = timestamp_ms % (24 * 60 * 60 * 1000);
        let period_index = (ms_since_midnight / (30 * 60 * 1000)) as usize;
        
        // Map to letters: A-Z, then AA-AV for extended sessions
        let letter = if period_index < 26 {
            (b'A' + period_index as u8) as char
        } else {
            // Extended format for periods beyond Z (26-47)
            (b'A' + (period_index - 26) as u8) as char
        };
        
        let period_start = (timestamp_ms / (30 * 60 * 1000)) * (30 * 60 * 1000);
        let period_end = period_start + (30 * 60 * 1000);
        
        Self {
            letter,
            start_time: period_start,
            end_time: period_end,
        }
    }
    
    /// Check if this is part of the Initial Balance (first hour, periods A & B)
    pub fn is_initial_balance(&self) -> bool {
        self.letter == 'A' || self.letter == 'B'
    }
}

/// Price level data for TPO profile
#[derive(Debug, Clone, Serialize)]
pub struct TpoPriceLevel {
    pub price: f64,
    pub tpo_count: u32,
    pub volume: f64,
    pub periods: Vec<char>,  // Which periods touched this price
    pub is_poc: bool,        // Point of Control
    pub in_value_area: bool, // Within Value Area
}

/// TPO Profile for a session/day
#[derive(Debug, Clone, Serialize)]
pub struct TpoProfile {
    pub session_start: u64,
    pub session_end: u64,
    pub price_levels: BTreeMap<i64, TpoPriceLevel>, // Price in cents as key for precision
    pub poc_price: f64,
    pub value_area_high: f64,
    pub value_area_low: f64,
    pub initial_balance_high: f64,
    pub initial_balance_low: f64,
    pub total_volume: f64,
    pub total_tpos: u32,
    pub current_period: TpoPeriod,
    pub tick_size: f64, // Price granularity (e.g., 0.1 for 10 cent ticks)
}

impl TpoProfile {
    pub fn new(session_start: u64, tick_size: f64) -> Self {
        Self {
            session_start,
            session_end: session_start + (24 * 60 * 60 * 1000), // 24 hours by default
            price_levels: BTreeMap::new(),
            poc_price: 0.0,
            value_area_high: 0.0,
            value_area_low: 0.0,
            initial_balance_high: 0.0,
            initial_balance_low: 0.0,
            total_volume: 0.0,
            total_tpos: 0,
            current_period: TpoPeriod::from_timestamp(session_start),
            tick_size,
        }
    }
    
    /// Normalize price to tick level
    fn normalize_price(&self, price: f64) -> i64 {
        ((price / self.tick_size).round() * self.tick_size * 100.0) as i64
    }
    
    /// Add a trade to the TPO profile
    pub fn add_trade(&mut self, price: f64, volume: f64, timestamp_ms: u64) -> bool {
        let period = TpoPeriod::from_timestamp(timestamp_ms);
        let normalized_price = self.normalize_price(price);
        
        // Update current period if changed
        if period != self.current_period {
            self.current_period = period;
        }
        
        // Update or create price level
        let level = self.price_levels.entry(normalized_price).or_insert_with(|| {
            TpoPriceLevel {
                price: (normalized_price as f64) / 100.0,
                tpo_count: 0,
                volume: 0.0,
                periods: Vec::new(),
                is_poc: false,
                in_value_area: false,
            }
        });
        
        // Add period letter if not already present
        if !level.periods.contains(&period.letter) {
            level.periods.push(period.letter);
            level.tpo_count += 1;
            self.total_tpos += 1;
        }
        
        level.volume += volume;
        self.total_volume += volume;
        
        // Update Initial Balance if in first hour
        if period.is_initial_balance() {
            let actual_price = (normalized_price as f64) / 100.0;
            if self.initial_balance_high == 0.0 || actual_price > self.initial_balance_high {
                self.initial_balance_high = actual_price;
            }
            if self.initial_balance_low == 0.0 || actual_price < self.initial_balance_low {
                self.initial_balance_low = actual_price;
            }
        }
        
        // Recalculate POC and Value Area and return if significant change
        self.calculate_poc_and_value_area()
    }
    
    /// Calculate Point of Control and Value Area
    /// Returns true if POC changed significantly
    fn calculate_poc_and_value_area(&mut self) -> bool {
        let old_poc = self.poc_price;
        if self.price_levels.is_empty() {
            return false;
        }
        
        // Reset all POC and VA flags
        for level in self.price_levels.values_mut() {
            level.is_poc = false;
            level.in_value_area = false;
        }
        
        // Find POC (price with most TPOs)
        let mut max_tpos = 0u32;
        let mut poc_price_key = 0i64;
        
        for (&price_key, level) in &self.price_levels {
            if level.tpo_count > max_tpos {
                max_tpos = level.tpo_count;
                poc_price_key = price_key;
            }
        }
        
        self.poc_price = (poc_price_key as f64) / 100.0;
        if let Some(poc_level) = self.price_levels.get_mut(&poc_price_key) {
            poc_level.is_poc = true;
        }
        
        // Calculate Value Area (70% of volume centered around POC)
        let target_volume = self.total_volume * 0.7;
        let mut va_volume = 0.0;
        let mut va_high_key = poc_price_key;
        let mut va_low_key = poc_price_key;
        
        // Start with POC volume
        if let Some(poc_level) = self.price_levels.get(&poc_price_key) {
            va_volume = poc_level.volume;
        }
        
        // Expand outward from POC until we have 70% of volume
        while va_volume < target_volume {
            let mut added = false;
            
            // Try to add the next higher price
            let next_high = va_high_key + (self.tick_size * 100.0) as i64;
            if let Some(high_level) = self.price_levels.get(&next_high) {
                if va_volume + high_level.volume <= target_volume * 1.1 { // Allow 10% overshoot
                    va_volume += high_level.volume;
                    va_high_key = next_high;
                    added = true;
                }
            }
            
            // Try to add the next lower price
            let next_low = va_low_key - (self.tick_size * 100.0) as i64;
            if let Some(low_level) = self.price_levels.get(&next_low) {
                if va_volume + low_level.volume <= target_volume * 1.1 {
                    va_volume += low_level.volume;
                    va_low_key = next_low;
                    added = true;
                }
            }
            
            if !added {
                break; // Can't expand further
            }
        }
        
        self.value_area_high = (va_high_key as f64) / 100.0;
        self.value_area_low = (va_low_key as f64) / 100.0;
        
        // Mark all prices in value area
        let keys_in_va: Vec<i64> = self.price_levels.keys()
            .filter(|&&k| k >= va_low_key && k <= va_high_key)
            .copied()
            .collect();
        
        for price_key in keys_in_va {
            if let Some(level) = self.price_levels.get_mut(&price_key) {
                level.in_value_area = true;
            }
        }
        
        // Check if POC changed significantly (more than 0.1% move)
        (old_poc - self.poc_price).abs() > old_poc * 0.001
    }
    
    /// Get a compact representation for WebSocket transmission
    pub fn to_compact(&self) -> CompactTpoProfile {
        CompactTpoProfile {
            poc: self.poc_price,
            vah: self.value_area_high,
            val: self.value_area_low,
            ibh: self.initial_balance_high,
            ibl: self.initial_balance_low,
            period: self.current_period.letter,
            levels: self.price_levels.values()
                .filter(|l| l.tpo_count > 0)
                .map(|l| CompactTpoLevel {
                    p: l.price,
                    t: l.tpo_count,
                    v: l.volume,
                })
                .collect(),
        }
    }
}

/// Compact TPO profile for efficient WebSocket transmission
#[derive(Debug, Clone, Serialize)]
pub struct CompactTpoProfile {
    pub poc: f64,  // Point of Control
    pub vah: f64,  // Value Area High
    pub val: f64,  // Value Area Low
    pub ibh: f64,  // Initial Balance High
    pub ibl: f64,  // Initial Balance Low
    pub period: char, // Current period letter
    pub levels: Vec<CompactTpoLevel>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompactTpoLevel {
    pub p: f64,  // price
    pub t: u32,  // tpo count
    pub v: f64,  // volume
}

/// Manager for multiple TPO profiles (daily, weekly, etc.)
#[derive(Debug)]
pub struct TpoProfileManager {
    pub daily_profile: Arc<RwLock<TpoProfile>>,
    pub weekly_profile: Arc<RwLock<TpoProfile>>,
    pub tick_size: f64,
}

impl TpoProfileManager {
    pub fn new(tick_size: f64) -> Self {
        let now = Self::current_time_ms();
        let daily_start = Self::get_daily_session_start(now);
        let weekly_start = Self::get_weekly_session_start(now);
        
        Self {
            daily_profile: Arc::new(RwLock::new(TpoProfile::new(daily_start, tick_size))),
            weekly_profile: Arc::new(RwLock::new(TpoProfile::new(weekly_start, tick_size))),
            tick_size,
        }
    }
    
    /// Process a new trade
    /// Returns true if POC changed significantly
    pub fn process_trade(&self, price: f64, volume: f64, timestamp_ms: u64) -> bool {
        let mut significant_change = false;
        
        // Check if we need to reset daily profile
        let daily_start = Self::get_daily_session_start(timestamp_ms);
        {
            let mut daily = self.daily_profile.write();
            if daily.session_start != daily_start {
                *daily = TpoProfile::new(daily_start, self.tick_size);
            }
            if daily.add_trade(price, volume, timestamp_ms) {
                significant_change = true;
            }
        }
        
        // Check if we need to reset weekly profile
        let weekly_start = Self::get_weekly_session_start(timestamp_ms);
        {
            let mut weekly = self.weekly_profile.write();
            if weekly.session_start != weekly_start {
                *weekly = TpoProfile::new(weekly_start, self.tick_size);
            }
            // We don't need to track weekly changes for broadcasts
            let _ = weekly.add_trade(price, volume, timestamp_ms);
        }
        
        significant_change
    }
    
    /// Get daily session start (00:00 UTC)
    fn get_daily_session_start(timestamp_ms: u64) -> u64 {
        (timestamp_ms / (24 * 60 * 60 * 1000)) * (24 * 60 * 60 * 1000)
    }
    
    /// Get weekly session start (Monday 00:00 UTC)
    fn get_weekly_session_start(timestamp_ms: u64) -> u64 {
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
        
        let monday_start = dt.date_naive()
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
    fn test_tpo_period_creation() {
        // Test period A (00:00 - 00:30)
        let period_a = TpoPeriod::from_timestamp(1704067200000); // 2024-01-01 00:00:00
        assert_eq!(period_a.letter, 'A');
        assert!(period_a.is_initial_balance());
        
        // Test period B (00:30 - 01:00)
        let period_b = TpoPeriod::from_timestamp(1704069000000); // 2024-01-01 00:30:00
        assert_eq!(period_b.letter, 'B');
        assert!(period_b.is_initial_balance());
        
        // Test period C (01:00 - 01:30)
        let period_c = TpoPeriod::from_timestamp(1704070800000); // 2024-01-01 01:00:00
        assert_eq!(period_c.letter, 'C');
        assert!(!period_c.is_initial_balance());
    }
    
    #[test]
    fn test_tpo_profile_poc_calculation() {
        let mut profile = TpoProfile::new(1704067200000, 0.1);
        
        // Add trades at different prices
        profile.add_trade(100.0, 10.0, 1704067200000); // Period A
        profile.add_trade(100.1, 20.0, 1704067200000); // Period A
        profile.add_trade(100.1, 15.0, 1704069000000); // Period B
        profile.add_trade(100.2, 5.0, 1704070800000);  // Period C
        
        // POC should be 100.1 (most TPO periods)
        assert_eq!(profile.poc_price, 100.1);
        assert_eq!(profile.total_tpos, 4);
    }
}