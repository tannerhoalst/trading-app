use super::stochastic::{JumpParameters, MeanReversionParameters};
use super::types::{DeviationBand, PerpImbalance, TapeSpeed, TpoSummary, VolumeProfileSummary};
use std::collections::VecDeque;

/// Rolling window for parameter estimation
const ESTIMATION_WINDOW_SIZE: usize = 60; // 60 minutes of data

/// Stochastic parameters estimated from market microstructure
#[derive(Debug, Clone)]
pub struct StochasticParameters {
    // Current market state
    pub current_price: f64,
    pub current_time: u64,
    
    // GBM parameters
    pub gbm_drift: f64,
    pub gbm_volatility: f64,
    
    // Jump diffusion parameters
    pub jump_parameters: JumpParameters,
    
    // Mean reversion parameters
    pub mean_reversion: MeanReversionParameters,
    
    // Rolling windows for estimation
    price_returns: VecDeque<f64>,
    tape_speeds: VecDeque<f64>,
    imbalances: VecDeque<f64>,
    volatilities: VecDeque<f64>,
    
    // Calibration weights
    perp_imbalance_weight: f64,
    volume_skew_weight: f64,
    tape_momentum_weight: f64,
}

impl StochasticParameters {
    /// Create new parameter estimator
    pub fn new() -> Self {
        Self {
            current_price: 100000.0, // Default BTC price
            current_time: 0,
            gbm_drift: 0.0,
            gbm_volatility: 0.01, // 1% default volatility
            jump_parameters: JumpParameters {
                intensity: 0.1,   // 0.1 jumps per hour
                mean_size: 0.0,
                volatility: 0.01,
            },
            mean_reversion: MeanReversionParameters {
                theta: 0.5,
                mu: 100000.0,
                sigma: 0.01,
            },
            price_returns: VecDeque::with_capacity(ESTIMATION_WINDOW_SIZE),
            tape_speeds: VecDeque::with_capacity(ESTIMATION_WINDOW_SIZE),
            imbalances: VecDeque::with_capacity(ESTIMATION_WINDOW_SIZE),
            volatilities: VecDeque::with_capacity(ESTIMATION_WINDOW_SIZE),
            perp_imbalance_weight: 0.4,
            volume_skew_weight: 0.3,
            tape_momentum_weight: 0.3,
        }
    }
    
    /// Update parameters from market data
    pub fn update_from_market_data(
        &mut self,
        current_price: f64,
        bands: &DeviationBand,
        tape: &TapeSpeed,
        imbalance: &PerpImbalance,
        tpo: &TpoSummary,
        volume_profile: &VolumeProfileSummary,
    ) {
        // Update current state
        let prev_price = self.current_price;
        self.current_price = current_price;
        self.current_time = current_unix_time();
        
        // Calculate return
        let price_return = (current_price / prev_price).ln();
        self.price_returns.push_back(price_return);
        if self.price_returns.len() > ESTIMATION_WINDOW_SIZE {
            let _ = self.price_returns.pop_front();
        }
        
        // Update rolling windows
        self.tape_speeds.push_back(tape.relative_tape_speed);
        if self.tape_speeds.len() > ESTIMATION_WINDOW_SIZE {
            let _ = self.tape_speeds.pop_front();
        }
        
        self.imbalances.push_back(imbalance.relative_perp_imbalance);
        if self.imbalances.len() > ESTIMATION_WINDOW_SIZE {
            let _ = self.imbalances.pop_front();
        }
        
        // Calculate volatility from deviation bands
        if bands.vwap > 0.0 {
            let vol = bands.std / bands.vwap;
            self.volatilities.push_back(vol);
            if self.volatilities.len() > ESTIMATION_WINDOW_SIZE {
                let _ = self.volatilities.pop_front();
            }
        }
        
        // Estimate GBM parameters
        self.estimate_gbm_parameters(imbalance, volume_profile, tape, bands);
        
        // Estimate jump parameters
        self.estimate_jump_parameters(tape, imbalance);
        
        // Estimate mean reversion parameters
        self.estimate_mean_reversion_parameters(tpo, volume_profile, bands);
    }
    
    /// Estimate GBM drift and volatility
    fn estimate_gbm_parameters(
        &mut self,
        imbalance: &PerpImbalance,
        volume_profile: &VolumeProfileSummary,
        _tape: &TapeSpeed,
        bands: &DeviationBand,
    ) {
        // Calculate drift components
        let normalized_imbalance = imbalance.relative_perp_imbalance.max(-1.0).min(1.0);
        
        // Volume skew from profile
        let volume_skew = if volume_profile.total_volume > 0.0 {
            let delta_ratio = volume_profile.delta / volume_profile.total_volume;
            delta_ratio.max(-1.0).min(1.0)
        } else {
            0.0
        };
        
        // Tape speed momentum (normalized)
        let tape_momentum = if self.tape_speeds.len() > 1 {
            let recent_avg = self.tape_speeds.iter().take(5).sum::<f64>() / 5.0_f64.min(self.tape_speeds.len() as f64);
            let longer_avg = self.tape_speeds.iter().sum::<f64>() / self.tape_speeds.len() as f64;
            ((recent_avg - longer_avg) / (longer_avg + 1e-10)).max(-1.0).min(1.0)
        } else {
            0.0
        };
        
        // Weighted drift calculation (annualized)
        self.gbm_drift = (
            self.perp_imbalance_weight * normalized_imbalance +
            self.volume_skew_weight * volume_skew +
            self.tape_momentum_weight * tape_momentum
        ) * 0.5; // Scale to reasonable annual drift
        
        // Volatility from deviation bands
        if bands.vwap > 0.0 {
            let instantaneous_vol = bands.std / bands.vwap;
            
            // Use exponential smoothing for stability
            let alpha = 0.1; // Smoothing factor
            self.gbm_volatility = alpha * instantaneous_vol + (1.0 - alpha) * self.gbm_volatility;
            
            // Annualize (assuming minute data)
            self.gbm_volatility *= (252.0 * 24.0 * 60.0_f64).sqrt(); // Trading days * hours * minutes
        }
    }
    
    /// Estimate jump diffusion parameters
    fn estimate_jump_parameters(&mut self, _tape: &TapeSpeed, imbalance: &PerpImbalance) {
        // Jump intensity based on tape speed spikes
        if self.tape_speeds.len() >= 10 {
            let mean_speed = self.tape_speeds.iter().sum::<f64>() / self.tape_speeds.len() as f64;
            let std_speed = {
                let variance = self.tape_speeds.iter()
                    .map(|x| (x - mean_speed).powi(2))
                    .sum::<f64>() / self.tape_speeds.len() as f64;
                variance.sqrt()
            };
            
            // Count spikes above 3 sigma
            let spike_threshold = mean_speed + 3.0 * std_speed;
            let spike_count = self.tape_speeds.iter()
                .filter(|&&s| s > spike_threshold)
                .count();
            
            // Estimate hourly jump rate
            self.jump_parameters.intensity = (spike_count as f64 / self.tape_speeds.len() as f64) * 60.0;
        }
        
        // Jump size based on extreme imbalances
        let extreme_threshold = 0.8;
        if imbalance.relative_perp_imbalance.abs() > extreme_threshold {
            // Larger jumps when imbalance is extreme
            self.jump_parameters.mean_size = imbalance.relative_perp_imbalance * 0.01; // 1% jump for extreme imbalance
            self.jump_parameters.volatility = 0.005; // 0.5% jump volatility
        } else {
            // Decay towards zero for normal conditions
            self.jump_parameters.mean_size *= 0.95;
            self.jump_parameters.volatility = 0.002;
        }
    }
    
    /// Estimate mean reversion parameters
    fn estimate_mean_reversion_parameters(
        &mut self,
        tpo: &TpoSummary,
        volume_profile: &VolumeProfileSummary,
        bands: &DeviationBand,
    ) {
        // Mean level: use Volume POC or VWAP
        self.mean_reversion.mu = if volume_profile.poc > 0.0 {
            volume_profile.poc
        } else if bands.vwap > 0.0 {
            bands.vwap
        } else {
            self.current_price
        };
        
        // Reversion speed based on TPO value area strength
        if tpo.value_area_high > 0.0 && tpo.value_area_low > 0.0 {
            let value_area_width = (tpo.value_area_high - tpo.value_area_low) / tpo.poc.max(1.0);
            
            // Tighter value area = stronger mean reversion
            self.mean_reversion.theta = (1.0 / (value_area_width + 0.01)).min(2.0);
        }
        
        // Volatility around mean
        self.mean_reversion.sigma = self.gbm_volatility * 0.5; // Use half of GBM volatility
    }
}

/// Helper function to get current Unix timestamp in milliseconds
fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_parameter_initialization() {
        let params = StochasticParameters::new();
        assert_eq!(params.current_price, 100000.0);
        assert_eq!(params.gbm_drift, 0.0);
        assert!(params.gbm_volatility > 0.0);
    }
    
    #[test]
    fn test_drift_calculation() {
        let mut params = StochasticParameters::new();
        
        let bands = DeviationBand {
            vwap: 100000.0,
            std: 1000.0,
            outer_upper: 102500.0,
            outer_lower: 97500.0,
            inner_upper: 101000.0,
            inner_lower: 99000.0,
        };
        
        let tape = TapeSpeed {
            number_of_trades: 100,
            relative_tape_speed: 1.5,
        };
        
        let imbalance = PerpImbalance {
            perp_imbalance: 1000.0,
            relative_perp_imbalance: 0.5,
            open_interest: 50000.0,
            relative_open_interest: 1.0,
            perp_volume_delta: 500.0,
            spot_volume_delta: -500.0,
        };
        
        let tpo = TpoSummary {
            poc: 100000.0,
            value_area_high: 100500.0,
            value_area_low: 99500.0,
            initial_balance_high: 100200.0,
            initial_balance_low: 99800.0,
            current_period: 'A',
            total_tpos: 100,
        };
        
        let volume_profile = VolumeProfileSummary {
            poc: 100000.0,
            value_area_high: 100500.0,
            value_area_low: 99500.0,
            total_volume: 10000.0,
            delta: 500.0,
            high_volume_nodes: vec![],
            low_volume_nodes: vec![],
        };
        
        params.update_from_market_data(
            100100.0,
            &bands,
            &tape,
            &imbalance,
            &tpo,
            &volume_profile,
        );
        
        // Drift should be influenced by positive imbalance and volume delta
        assert!(params.gbm_drift != 0.0);
        assert!(params.gbm_volatility > 0.0);
    }
    
    #[test]
    fn test_rolling_window_size_limit() {
        let mut params = StochasticParameters::new();
        
        for i in 0..100 {
            params.price_returns.push_back(i as f64);
            if params.price_returns.len() > ESTIMATION_WINDOW_SIZE {
                let _ = params.price_returns.pop_front();
            }
        }
        
        assert_eq!(params.price_returns.len(), ESTIMATION_WINDOW_SIZE);
    }
}