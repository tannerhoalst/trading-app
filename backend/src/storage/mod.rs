use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct StoredTrade {
    pub price: f64,
    pub quantity: f64,
    pub is_buyer_maker: bool,
    pub timestamp: u64,
    pub datetime: String,
}

impl StoredTrade {
    pub fn new(price: f64, quantity: f64, is_buyer_maker: bool, timestamp: u64) -> Self {
        let datetime = DateTime::<Utc>::from_timestamp_millis(timestamp as i64)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_else(|| "invalid".to_string());
        
        Self {
            price,
            quantity,
            is_buyer_maker,
            timestamp,
            datetime,
        }
    }
}

pub struct DataStorage {
    data_dir: String,
    buffer: Vec<StoredTrade>,
    last_flush: std::time::Instant,
}

impl DataStorage {
    pub fn new(data_dir: &str) -> Self {
        fs::create_dir_all(data_dir).ok();
        
        Self {
            data_dir: data_dir.to_string(),
            buffer: Vec::new(),
            last_flush: std::time::Instant::now(),
        }
    }
    
    pub fn add_trade(&mut self, trade: StoredTrade) -> Result<(), Box<dyn std::error::Error>> {
        self.buffer.push(trade);
        
        // Flush every 100 trades or every 30 seconds
        if self.buffer.len() >= 100 || self.last_flush.elapsed().as_secs() > 30 {
            self.flush()?;
        }
        
        Ok(())
    }
    
    pub fn flush(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        
        let date = Utc::now().format("%Y-%m-%d").to_string();
        let dir = format!("{}/{}", self.data_dir, date);
        fs::create_dir_all(&dir)?;
        
        let hour = Utc::now().format("%H").to_string();
        let file_path = format!("{}/trades_{}.jsonl", dir, hour);
        
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file_path)?;
        
        for trade in &self.buffer {
            writeln!(file, "{}", serde_json::to_string(trade)?)?;
        }
        
        println!("💾 Saved {} trades to {}", self.buffer.len(), file_path);
        
        self.buffer.clear();
        self.last_flush = std::time::Instant::now();
        
        Ok(())
    }
    
    pub fn load_today_data(&self) -> Result<Vec<StoredTrade>, Box<dyn std::error::Error>> {
        let date = Utc::now().format("%Y-%m-%d").to_string();
        let dir = format!("{}/{}", self.data_dir, date);
        
        let mut all_trades = Vec::new();
        
        if Path::new(&dir).exists() {
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                
                if path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                    let file = fs::File::open(&path)?;
                    let reader = BufReader::new(file);
                    
                    for line in reader.lines() {
                        if let Ok(line) = line {
                            if let Ok(trade) = serde_json::from_str::<StoredTrade>(&line) {
                                all_trades.push(trade);
                            }
                        }
                    }
                }
            }
            
            all_trades.sort_by_key(|t| t.timestamp);
            println!("📊 Loaded {} trades from today's stored data", all_trades.len());
        }
        
        Ok(all_trades)
    }
    
    pub fn load_recent_data(&self, hours: usize) -> Result<Vec<StoredTrade>, Box<dyn std::error::Error>> {
        let now = Utc::now();
        let start = now - chrono::Duration::hours(hours as i64);
        
        let start_date = start.format("%Y-%m-%d").to_string();
        let end_date = now.format("%Y-%m-%d").to_string();
        
        self.load_date_range(&start_date, &end_date)
    }
    
    pub fn load_date_range(&self, start_date: &str, end_date: &str) -> Result<Vec<StoredTrade>, Box<dyn std::error::Error>> {
        let mut all_trades = Vec::new();
        
        let start = chrono::NaiveDate::parse_from_str(start_date, "%Y-%m-%d")?;
        let end = chrono::NaiveDate::parse_from_str(end_date, "%Y-%m-%d")?;
        
        let mut current = start;
        while current <= end {
            let date_str = current.format("%Y-%m-%d").to_string();
            let dir = format!("{}/{}", self.data_dir, date_str);
            
            if Path::new(&dir).exists() {
                for entry in fs::read_dir(&dir)? {
                    let entry = entry?;
                    let path = entry.path();
                    
                    if path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                        let file = fs::File::open(&path)?;
                        let reader = BufReader::new(file);
                        
                        for line in reader.lines() {
                            if let Ok(line) = line {
                                if let Ok(trade) = serde_json::from_str::<StoredTrade>(&line) {
                                    all_trades.push(trade);
                                }
                            }
                        }
                    }
                }
            }
            
            current = current.succ_opt().unwrap_or(current);
        }
        
        all_trades.sort_by_key(|t| t.timestamp);
        println!("📊 Loaded {} trades from {} to {}", all_trades.len(), start_date, end_date);
        
        Ok(all_trades)
    }
}