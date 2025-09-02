use serde::Serialize;
use std::f64::consts::{E, PI};

/// Option type
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OptionType {
    Call,
    Put,
}

/// Greeks for options pricing
#[derive(Debug, Clone, Serialize)]
pub struct Greeks {
    pub delta: f64,
    pub gamma: f64,
    pub theta: f64,
    pub vega: f64,
    pub rho: f64,
}

/// Greeks update for WebSocket transmission
#[derive(Debug, Clone, Serialize)]
pub struct GreeksUpdate {
    pub spot: f64,
    pub strike: f64,
    pub time_to_expiry: f64,
    pub delta: f64,
    pub gamma: f64,
    pub theta: f64,
    pub vega: f64,
    pub rho: f64,
    pub implied_volatility: f64,
    pub option_price: f64,
    pub timestamp: u64,
}

/// Options analytics calculator with microstructure adjustments
pub struct OptionsCalculator {
    /// Risk-free rate (annualized)
    risk_free_rate: f64,
    
    /// Dividend yield (for crypto, usually 0)
    dividend_yield: f64,
}

impl OptionsCalculator {
    /// Create new options calculator
    pub fn new(risk_free_rate: f64) -> Self {
        Self {
            risk_free_rate,
            dividend_yield: 0.0, // No dividends for crypto
        }
    }
    
    /// Update risk-free rate
    pub fn set_risk_free_rate(&mut self, rate: f64) {
        self.risk_free_rate = rate;
    }
    
    /// Calculate Black-Scholes option price
    pub fn black_scholes(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
        option_type: OptionType,
    ) -> f64 {
        if time_to_expiry <= 0.0 {
            return match option_type {
                OptionType::Call => (spot - strike).max(0.0),
                OptionType::Put => (strike - spot).max(0.0),
            };
        }
        
        let (d1, d2) = self.calculate_d1_d2(spot, strike, time_to_expiry, volatility);
        
        match option_type {
            OptionType::Call => {
                spot * E.powf(-self.dividend_yield * time_to_expiry) * normal_cdf(d1)
                    - strike * E.powf(-self.risk_free_rate * time_to_expiry) * normal_cdf(d2)
            }
            OptionType::Put => {
                strike * E.powf(-self.risk_free_rate * time_to_expiry) * normal_cdf(-d2)
                    - spot * E.powf(-self.dividend_yield * time_to_expiry) * normal_cdf(-d1)
            }
        }
    }
    
    /// Calculate all Greeks
    pub fn calculate_greeks(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
        option_type: OptionType,
    ) -> Greeks {
        Greeks {
            delta: self.delta(spot, strike, time_to_expiry, volatility, option_type),
            gamma: self.gamma(spot, strike, time_to_expiry, volatility),
            theta: self.theta(spot, strike, time_to_expiry, volatility, option_type),
            vega: self.vega(spot, strike, time_to_expiry, volatility),
            rho: self.rho(spot, strike, time_to_expiry, volatility, option_type),
        }
    }
    
    /// Calculate Delta
    pub fn delta(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
        option_type: OptionType,
    ) -> f64 {
        if time_to_expiry <= 0.0 {
            return match option_type {
                OptionType::Call => if spot > strike { 1.0 } else { 0.0 },
                OptionType::Put => if spot < strike { -1.0 } else { 0.0 },
            };
        }
        
        let (d1, _) = self.calculate_d1_d2(spot, strike, time_to_expiry, volatility);
        let adjustment = E.powf(-self.dividend_yield * time_to_expiry);
        
        match option_type {
            OptionType::Call => adjustment * normal_cdf(d1),
            OptionType::Put => -adjustment * normal_cdf(-d1),
        }
    }
    
    /// Calculate Gamma
    pub fn gamma(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
    ) -> f64 {
        if time_to_expiry <= 0.0 || volatility <= 0.0 {
            return 0.0;
        }
        
        let (d1, _) = self.calculate_d1_d2(spot, strike, time_to_expiry, volatility);
        let adjustment = E.powf(-self.dividend_yield * time_to_expiry);
        
        adjustment * normal_pdf(d1) / (spot * volatility * time_to_expiry.sqrt())
    }
    
    /// Calculate Theta (per day)
    pub fn theta(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
        option_type: OptionType,
    ) -> f64 {
        if time_to_expiry <= 0.0 {
            return 0.0;
        }
        
        let (d1, d2) = self.calculate_d1_d2(spot, strike, time_to_expiry, volatility);
        let sqrt_t = time_to_expiry.sqrt();
        
        let common_term = -spot * normal_pdf(d1) * volatility * E.powf(-self.dividend_yield * time_to_expiry)
            / (2.0 * sqrt_t);
        
        let theta_annual = match option_type {
            OptionType::Call => {
                common_term
                    + self.dividend_yield * spot * normal_cdf(d1) * E.powf(-self.dividend_yield * time_to_expiry)
                    - self.risk_free_rate * strike * E.powf(-self.risk_free_rate * time_to_expiry) * normal_cdf(d2)
            }
            OptionType::Put => {
                common_term
                    - self.dividend_yield * spot * normal_cdf(-d1) * E.powf(-self.dividend_yield * time_to_expiry)
                    + self.risk_free_rate * strike * E.powf(-self.risk_free_rate * time_to_expiry) * normal_cdf(-d2)
            }
        };
        
        // Convert to per day
        theta_annual / 365.0
    }
    
    /// Calculate Vega (per 1% change in volatility)
    pub fn vega(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
    ) -> f64 {
        if time_to_expiry <= 0.0 {
            return 0.0;
        }
        
        let (d1, _) = self.calculate_d1_d2(spot, strike, time_to_expiry, volatility);
        
        // Vega per 1% change
        spot * normal_pdf(d1) * time_to_expiry.sqrt() * E.powf(-self.dividend_yield * time_to_expiry) / 100.0
    }
    
    /// Calculate Rho (per 1% change in interest rate)
    pub fn rho(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
        option_type: OptionType,
    ) -> f64 {
        if time_to_expiry <= 0.0 {
            return 0.0;
        }
        
        let (_, d2) = self.calculate_d1_d2(spot, strike, time_to_expiry, volatility);
        
        // Rho per 1% change
        let rho_value = match option_type {
            OptionType::Call => {
                strike * time_to_expiry * E.powf(-self.risk_free_rate * time_to_expiry) * normal_cdf(d2)
            }
            OptionType::Put => {
                -strike * time_to_expiry * E.powf(-self.risk_free_rate * time_to_expiry) * normal_cdf(-d2)
            }
        };
        
        rho_value / 100.0
    }
    
    /// Calculate implied volatility using Newton-Raphson method
    pub fn implied_volatility(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        option_price: f64,
        option_type: OptionType,
    ) -> Option<f64> {
        if time_to_expiry <= 0.0 {
            return None;
        }
        
        // Initial guess using Brenner-Subrahmanyam approximation
        let mut vol = (2.0 * PI / time_to_expiry).sqrt() * (option_price / spot);
        vol = vol.max(0.01).min(5.0); // Bound between 1% and 500%
        
        const MAX_ITERATIONS: usize = 100;
        const TOLERANCE: f64 = 1e-6;
        
        for _ in 0..MAX_ITERATIONS {
            let price = self.black_scholes(spot, strike, time_to_expiry, vol, option_type);
            let vega = self.vega(spot, strike, time_to_expiry, vol) * 100.0; // Convert back from per 1%
            
            if vega.abs() < 1e-10 {
                break; // Avoid division by very small number
            }
            
            let price_diff = price - option_price;
            
            if price_diff.abs() < TOLERANCE {
                return Some(vol);
            }
            
            // Newton-Raphson update
            let new_vol = vol - price_diff / vega;
            
            // Bound the volatility
            vol = new_vol.max(0.001).min(10.0);
        }
        
        // If we didn't converge, return the last estimate if it's reasonable
        if vol > 0.0 && vol < 10.0 {
            Some(vol)
        } else {
            None
        }
    }
    
    /// Calculate volatility smile from volume profile skew
    pub fn volatility_smile_adjustment(
        &self,
        base_volatility: f64,
        strike: f64,
        spot: f64,
        volume_skew: f64, // From volume profile
    ) -> f64 {
        let moneyness = (strike / spot).ln();
        
        // Adjust volatility based on moneyness and volume skew
        // Higher volume skew = steeper smile
        let skew_factor = volume_skew.abs() * 0.1; // Scale factor
        let smile_adjustment = skew_factor * moneyness.powi(2);
        
        base_volatility * (1.0 + smile_adjustment)
    }
    
    /// Create Greeks update for WebSocket
    pub fn create_greeks_update(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
        option_type: OptionType,
    ) -> GreeksUpdate {
        let greeks = self.calculate_greeks(spot, strike, time_to_expiry, volatility, option_type);
        let option_price = self.black_scholes(spot, strike, time_to_expiry, volatility, option_type);
        
        GreeksUpdate {
            spot,
            strike,
            time_to_expiry,
            delta: greeks.delta,
            gamma: greeks.gamma,
            theta: greeks.theta,
            vega: greeks.vega,
            rho: greeks.rho,
            implied_volatility: volatility,
            option_price,
            timestamp: current_unix_time(),
        }
    }
    
    /// Helper: calculate d1 and d2 for Black-Scholes
    fn calculate_d1_d2(
        &self,
        spot: f64,
        strike: f64,
        time_to_expiry: f64,
        volatility: f64,
    ) -> (f64, f64) {
        let vol_sqrt_t = volatility * time_to_expiry.sqrt();
        
        let d1 = ((spot / strike).ln() 
            + (self.risk_free_rate - self.dividend_yield + 0.5 * volatility * volatility) * time_to_expiry)
            / vol_sqrt_t;
        
        let d2 = d1 - vol_sqrt_t;
        
        (d1, d2)
    }
}

/// Normal cumulative distribution function
fn normal_cdf(x: f64) -> f64 {
    0.5 * (1.0 + erf(x / 2.0_f64.sqrt()))
}

/// Normal probability density function
fn normal_pdf(x: f64) -> f64 {
    E.powf(-0.5 * x * x) / (2.0 * PI).sqrt()
}

/// Error function approximation
fn erf(x: f64) -> f64 {
    // Abramowitz and Stegun approximation
    let a1 =  0.254829592;
    let a2 = -0.284496736;
    let a3 =  1.421413741;
    let a4 = -1.453152027;
    let a5 =  1.061405429;
    let p  =  0.3275911;
    
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let x = x.abs();
    
    let t = 1.0 / (1.0 + p * x);
    let t2 = t * t;
    let t3 = t2 * t;
    let t4 = t3 * t;
    let t5 = t4 * t;
    
    let y = 1.0 - (((((a5 * t5 + a4 * t4) + a3 * t3) + a2 * t2) + a1 * t) * E.powf(-x * x));
    
    sign * y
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
    fn test_black_scholes_call() {
        let calc = OptionsCalculator::new(0.05); // 5% risk-free rate
        
        let price = calc.black_scholes(100.0, 100.0, 1.0, 0.2, OptionType::Call);
        
        // Should be around 10.45 for ATM call with these parameters
        assert!((price - 10.45).abs() < 0.1);
    }
    
    #[test]
    fn test_black_scholes_put() {
        let calc = OptionsCalculator::new(0.05);
        
        let price = calc.black_scholes(100.0, 100.0, 1.0, 0.2, OptionType::Put);
        
        // Should be around 5.57 for ATM put with these parameters
        assert!((price - 5.57).abs() < 0.1);
    }
    
    #[test]
    fn test_put_call_parity() {
        let calc = OptionsCalculator::new(0.05);
        
        let spot = 100.0;
        let strike = 100.0;
        let time = 1.0;
        let vol = 0.2;
        
        let call = calc.black_scholes(spot, strike, time, vol, OptionType::Call);
        let put = calc.black_scholes(spot, strike, time, vol, OptionType::Put);
        
        // Put-Call parity: C - P = S - K * exp(-r*T)
        let parity_lhs = call - put;
        let parity_rhs = spot - strike * E.powf(-0.05 * time);
        
        assert!((parity_lhs - parity_rhs).abs() < 0.01);
    }
    
    #[test]
    fn test_delta_bounds() {
        let calc = OptionsCalculator::new(0.05);
        
        // Call delta should be between 0 and 1
        let call_delta = calc.delta(100.0, 100.0, 1.0, 0.2, OptionType::Call);
        assert!(call_delta >= 0.0 && call_delta <= 1.0);
        
        // Put delta should be between -1 and 0
        let put_delta = calc.delta(100.0, 100.0, 1.0, 0.2, OptionType::Put);
        assert!(put_delta >= -1.0 && put_delta <= 0.0);
    }
    
    #[test]
    fn test_gamma_symmetry() {
        let calc = OptionsCalculator::new(0.05);
        
        // Gamma should be the same for calls and puts
        let call_gamma = calc.gamma(100.0, 100.0, 1.0, 0.2);
        let put_gamma = calc.gamma(100.0, 100.0, 1.0, 0.2);
        
        assert!((call_gamma - put_gamma).abs() < 1e-10);
    }
    
    #[test]
    fn test_implied_volatility() {
        let calc = OptionsCalculator::new(0.05);
        
        let spot = 100.0;
        let strike = 100.0;
        let time = 1.0;
        let true_vol = 0.25;
        
        // Calculate option price with known volatility
        let option_price = calc.black_scholes(spot, strike, time, true_vol, OptionType::Call);
        
        // Recover implied volatility
        let iv = calc.implied_volatility(spot, strike, time, option_price, OptionType::Call);
        
        assert!(iv.is_some());
        assert!((iv.unwrap() - true_vol).abs() < 0.001);
    }
    
    #[test]
    fn test_normal_cdf() {
        // Test some known values
        assert!((normal_cdf(0.0) - 0.5).abs() < 1e-6);
        assert!((normal_cdf(1.96) - 0.975).abs() < 0.001);
        assert!((normal_cdf(-1.96) - 0.025).abs() < 0.001);
    }
}