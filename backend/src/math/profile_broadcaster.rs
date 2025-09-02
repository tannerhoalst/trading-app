use crate::math::tpo::{TpoProfileManager, CompactTpoProfile};
use crate::math::volume_profile::{VolumeProfileManager, CompactVolumeProfile};
use crate::websocket::outbound::WebSocketMessage;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio::time::{interval, Duration};

/// Helper for broadcasting TPO and Volume Profile updates via WebSocket
pub struct ProfileBroadcaster {
    tpo_manager: Arc<TpoProfileManager>,
    volume_manager: Arc<VolumeProfileManager>,
    tx: broadcast::Sender<String>,
}

impl ProfileBroadcaster {
    pub fn new(
        tpo_manager: Arc<TpoProfileManager>,
        volume_manager: Arc<VolumeProfileManager>,
        tx: broadcast::Sender<String>,
    ) -> Self {
        Self {
            tpo_manager,
            volume_manager,
            tx,
        }
    }
    
    /// Start periodic broadcasting of profile updates
    pub async fn start_periodic_broadcasts(self: Arc<Self>) {
        // Spawn task for TPO updates (every 30 minutes on period change)
        let tpo_broadcaster = self.clone();
        tokio::spawn(async move {
            let mut interval = interval(Duration::from_secs(30 * 60)); // 30 minutes
            loop {
                interval.tick().await;
                tpo_broadcaster.broadcast_tpo_update().await;
            }
        });
        
        // Spawn task for Volume Profile updates (every 5 minutes)
        let volume_broadcaster = self.clone();
        tokio::spawn(async move {
            let mut interval = interval(Duration::from_secs(5 * 60)); // 5 minutes
            loop {
                interval.tick().await;
                volume_broadcaster.broadcast_volume_profile_update().await;
            }
        });
        
        // Spawn task for full profile data (every 15 minutes)
        tokio::spawn(async move {
            let mut interval = interval(Duration::from_secs(15 * 60)); // 15 minutes
            loop {
                interval.tick().await;
                self.broadcast_full_profiles().await;
            }
        });
    }
    
    /// Broadcast TPO summary update
    pub async fn broadcast_tpo_update(&self) {
        let daily_profile = self.tpo_manager.daily_profile.read();
        let message = WebSocketMessage::TpoUpdate {
            time: current_time_ms(),
            poc: daily_profile.poc_price,
            value_area_high: daily_profile.value_area_high,
            value_area_low: daily_profile.value_area_low,
            ib_high: daily_profile.initial_balance_high,
            ib_low: daily_profile.initial_balance_low,
            period: daily_profile.current_period.letter,
            total_tpos: daily_profile.total_tpos,
        };
        
        if let Ok(json) = serde_json::to_string(&message) {
            let _ = self.tx.send(json);
        }
    }
    
    /// Broadcast Volume Profile summary update
    pub async fn broadcast_volume_profile_update(&self) {
        let session_profile = self.volume_manager.session_profile.read();
        let message = WebSocketMessage::VolumeProfileUpdate {
            time: current_time_ms(),
            poc: session_profile.poc_price,
            value_area_high: session_profile.value_area_high,
            value_area_low: session_profile.value_area_low,
            total_volume: session_profile.total_volume,
            delta: session_profile.total_buy_volume - session_profile.total_sell_volume,
            hvn: session_profile.high_volume_nodes.clone(),
            lvn: session_profile.low_volume_nodes.clone(),
        };
        
        if let Ok(json) = serde_json::to_string(&message) {
            let _ = self.tx.send(json);
        }
    }
    
    /// Broadcast full profile data for detailed visualization
    pub async fn broadcast_full_profiles(&self) {
        // Send full TPO profile
        {
            let daily_profile = self.tpo_manager.daily_profile.read();
            let message = WebSocketMessage::TpoFullProfile {
                time: current_time_ms(),
                session_start: daily_profile.session_start,
                profile: daily_profile.to_compact(),
            };
            
            if let Ok(json) = serde_json::to_string(&message) {
                let _ = self.tx.send(json);
            }
        }
        
        // Send full Volume Profile
        {
            let session_profile = self.volume_manager.session_profile.read();
            let message = WebSocketMessage::VolumeProfileFull {
                time: current_time_ms(),
                period_start: session_profile.period_start,
                profile: session_profile.to_compact(),
            };
            
            if let Ok(json) = serde_json::to_string(&message) {
                let _ = self.tx.send(json);
            }
        }
    }
    
    /// Called when significant changes occur (e.g., new POC, VA break)
    pub async fn broadcast_on_significant_change(&self) {
        // This can be called from the trade processing logic when:
        // 1. POC changes significantly
        // 2. Price breaks out of Value Area
        // 3. New high/low volume node appears
        self.broadcast_tpo_update().await;
        self.broadcast_volume_profile_update().await;
    }
}

fn current_time_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// Example integration with existing trade processing
pub async fn example_integration() {
    use crate::math::trades::{EnhancedCandlestickBuilder, TradeType};
    use tokio::sync::broadcast;
    
    // Create broadcast channel for WebSocket
    let (tx, _rx) = broadcast::channel::<String>(1000);
    
    // Create candlestick builder with TPO/Volume Profile
    let mut builder = EnhancedCandlestickBuilder::new(60); // 1-minute candles
    
    // Get the managers from the builder (you'd need to expose these via getters)
    // let tpo_manager = builder.get_tpo_manager();
    // let volume_manager = builder.get_volume_manager();
    
    // Create profile broadcaster
    // let broadcaster = Arc::new(ProfileBroadcaster::new(
    //     tpo_manager,
    //     volume_manager,
    //     tx.clone(),
    // ));
    
    // Start periodic broadcasts
    // broadcaster.clone().start_periodic_broadcasts().await;
    
    // Process trades (this would be in your main trading loop)
    let price = 100000.0;
    let quantity = 0.5;
    let is_buy = true;
    let timestamp = current_time_ms();
    
    // Process the trade
    if let Some(total_data) = builder.process_trade(
        price,
        quantity,
        is_buy,
        timestamp,
        TradeType::Perp,
    ) {
        // The total_data now includes TPO and Volume Profile summaries
        println!("TPO POC: {}", total_data.tpo.poc);
        println!("Volume POC: {}", total_data.volume_profile.poc);
        
        // Check for significant changes and broadcast if needed
        // broadcaster.broadcast_on_significant_change().await;
    }
}