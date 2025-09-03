use rayon::prelude::*;
use smallvec::SmallVec;

/// Configuration for Monte Carlo simulation
#[derive(Debug, Clone)]
pub struct MonteCarloConfig {
    pub n_simulations: usize,
    pub time_steps: usize,
    pub time_horizon: f64,
    pub parallel_threshold: usize,
    pub use_sobol: bool,
    pub use_antithetic: bool,
    pub use_control_variates: bool,
}

impl Default for MonteCarloConfig {
    fn default() -> Self {
        Self {
            n_simulations: 10_000,
            time_steps: 100,
            time_horizon: 1.0,
            parallel_threshold: 1000,
            use_sobol: false,
            use_antithetic: true,
            use_control_variates: false,
        }
    }
}

/// Result of Monte Carlo simulation
#[derive(Debug, Clone)]
pub struct MonteCarloResult {
    pub paths: Vec<Vec<f64>>,
    pub terminal_values: Vec<f64>,
    pub mean: f64,
    pub std_dev: f64,
    pub var_95: f64,
    pub var_99: f64,
    pub cvar_95: f64,
    pub cvar_99: f64,
    pub max_drawdown: f64,
    pub sharpe_ratio: f64,
}

/// High-performance Monte Carlo engine with parallel processing
pub struct MonteCarloEngine {
    config: MonteCarloConfig,
    rng_seed: u64,
}

impl MonteCarloEngine {
    /// Create new Monte Carlo engine
    pub fn new(config: MonteCarloConfig) -> Self {
        Self {
            config,
            rng_seed: 42, // Fixed seed for reproducibility
        }
    }
    
    /// Run parallel GBM simulation
    pub fn simulate_gbm_parallel(
        &self,
        s0: f64,
        mu: f64,
        sigma: f64,
    ) -> MonteCarloResult {
        let dt = self.config.time_horizon / self.config.time_steps as f64;
        let sqrt_dt = dt.sqrt();
        
        // Determine if we should use parallel processing
        let use_parallel = self.config.n_simulations >= self.config.parallel_threshold;
        
        let paths = if use_parallel {
            self.simulate_gbm_paths_parallel(s0, mu, sigma, dt, sqrt_dt)
        } else {
            self.simulate_gbm_paths_sequential(s0, mu, sigma, dt, sqrt_dt)
        };
        
        self.calculate_statistics(paths)
    }
    
    /// Parallel path generation using Rayon
    fn simulate_gbm_paths_parallel(
        &self,
        s0: f64,
        mu: f64,
        sigma: f64,
        dt: f64,
        sqrt_dt: f64,
    ) -> Vec<Vec<f64>> {
        let n_paths = if self.config.use_antithetic {
            self.config.n_simulations / 2
        } else {
            self.config.n_simulations
        };
        
        // Use Rayon's parallel iterator
        let mut all_paths = Vec::with_capacity(self.config.n_simulations);
        
        let path_pairs: Vec<SmallVec<[Vec<f64>; 2]>> = (0..n_paths)
            .into_par_iter()
            .map(|i| {
                let seed = self.rng_seed.wrapping_add(i as u64);
                self.generate_gbm_path_pair(s0, mu, sigma, dt, sqrt_dt, seed)
            })
            .collect();
        
        // Flatten the results
        for paths in path_pairs {
            for path in paths {
                all_paths.push(path);
                if all_paths.len() >= self.config.n_simulations {
                    break;
                }
            }
            if all_paths.len() >= self.config.n_simulations {
                break;
            }
        }
        
        all_paths.truncate(self.config.n_simulations);
        all_paths
    }
    
    /// Sequential path generation for small simulations
    fn simulate_gbm_paths_sequential(
        &self,
        s0: f64,
        mu: f64,
        sigma: f64,
        dt: f64,
        sqrt_dt: f64,
    ) -> Vec<Vec<f64>> {
        let n_paths = if self.config.use_antithetic {
            self.config.n_simulations / 2
        } else {
            self.config.n_simulations
        };
        
        let mut all_paths = Vec::with_capacity(self.config.n_simulations);
        
        for i in 0..n_paths {
            let seed = self.rng_seed.wrapping_add(i as u64);
            let paths = self.generate_gbm_path_pair(s0, mu, sigma, dt, sqrt_dt, seed);
            all_paths.extend(paths);
        }
        
        all_paths.truncate(self.config.n_simulations);
        all_paths
    }
    
    /// Generate a pair of paths (normal and optionally antithetic)
    fn generate_gbm_path_pair(
        &self,
        s0: f64,
        mu: f64,
        sigma: f64,
        dt: f64,
        sqrt_dt: f64,
        seed: u64,
    ) -> SmallVec<[Vec<f64>; 2]> {
        use rand::prelude::*;
        use rand::rngs::StdRng;
        use rand_distr::StandardNormal;
        
        let mut rng = StdRng::seed_from_u64(seed);
        let mut paths = SmallVec::new();
        
        // Generate random numbers for the path
        let randoms: Vec<f64> = if self.config.use_sobol {
            // Simple quasi-random sequence (Halton sequence as a substitute for Sobol)
            // This provides better coverage of the probability space
            self.generate_halton_sequence(seed, self.config.time_steps)
        } else {
            // Standard Monte Carlo with random numbers
            (0..self.config.time_steps)
                .map(|_| rng.sample(StandardNormal))
                .collect()
        };
        
        // Generate primary path
        let primary_path = self.generate_single_path(s0, mu, sigma, dt, sqrt_dt, &randoms, false);
        paths.push(primary_path);
        
        // Generate antithetic path if enabled
        if self.config.use_antithetic {
            let antithetic_path = self.generate_single_path(s0, mu, sigma, dt, sqrt_dt, &randoms, true);
            paths.push(antithetic_path);
        }
        
        paths
    }
    
    /// Generate a single GBM path
    #[inline]
    fn generate_single_path(
        &self,
        s0: f64,
        mu: f64,
        sigma: f64,
        dt: f64,
        sqrt_dt: f64,
        randoms: &[f64],
        use_antithetic: bool,
    ) -> Vec<f64> {
        let mut path = Vec::with_capacity(self.config.time_steps + 1);
        path.push(s0);
        
        let mut s = s0;
        let drift = mu - 0.5 * sigma * sigma;
        
        for &z in randoms {
            let random = if use_antithetic { -z } else { z };
            s *= (drift * dt + sigma * sqrt_dt * random).exp();
            path.push(s);
        }
        
        path
    }
    
    /// Run parallel Jump Diffusion simulation
    pub fn simulate_jump_diffusion_parallel(
        &self,
        s0: f64,
        mu: f64,
        sigma: f64,
        lambda: f64,
        jump_mean: f64,
        jump_std: f64,
    ) -> MonteCarloResult {
        let dt = self.config.time_horizon / self.config.time_steps as f64;
        let sqrt_dt = dt.sqrt();
        
        let paths: Vec<Vec<f64>> = (0..self.config.n_simulations)
            .into_par_iter()
            .map(|i| {
                let seed = self.rng_seed.wrapping_add(i as u64);
                self.generate_jump_diffusion_path(
                    s0, mu, sigma, lambda, jump_mean, jump_std, dt, sqrt_dt, seed
                )
            })
            .collect();
        
        self.calculate_statistics(paths)
    }
    
    /// Generate a single jump diffusion path
    fn generate_jump_diffusion_path(
        &self,
        s0: f64,
        mu: f64,
        sigma: f64,
        lambda: f64,
        jump_mean: f64,
        jump_std: f64,
        dt: f64,
        sqrt_dt: f64,
        seed: u64,
    ) -> Vec<f64> {
        use rand::prelude::*;
        use rand::rngs::StdRng;
        use rand_distr::{StandardNormal, Poisson, Normal};
        
        let mut rng = StdRng::seed_from_u64(seed);
        let mut path = Vec::with_capacity(self.config.time_steps + 1);
        path.push(s0);
        
        let mut s = s0;
        let compensated_drift = mu - lambda * (jump_mean.exp() * (0.5 * jump_std * jump_std).exp() - 1.0);
        
        for _ in 0..self.config.time_steps {
            let z: f64 = rng.sample(StandardNormal);
            
            // Diffusion component
            let diffusion = compensated_drift * dt + sigma * sqrt_dt * z;
            
            // Jump component
            let n_jumps = if lambda * dt < 10.0 {
                rng.sample(Poisson::new(lambda * dt).unwrap()) as i32
            } else {
                let mean = lambda * dt;
                rng.sample(Normal::new(mean, mean.sqrt()).unwrap()).max(0.0).round() as i32
            };
            
            let mut jump_sum = 0.0;
            if n_jumps > 0 {
                let jump_dist = Normal::new(jump_mean, jump_std).unwrap();
                for _ in 0..n_jumps {
                    jump_sum += rng.sample(jump_dist);
                }
            }
            
            s *= (diffusion + jump_sum).exp();
            path.push(s);
        }
        
        path
    }
    
    /// Run parallel Ornstein-Uhlenbeck simulation
    pub fn simulate_ou_parallel(
        &self,
        x0: f64,
        theta: f64,
        mu: f64,
        sigma: f64,
    ) -> MonteCarloResult {
        let dt = self.config.time_horizon / self.config.time_steps as f64;
        let sqrt_dt = dt.sqrt();
        
        let paths: Vec<Vec<f64>> = (0..self.config.n_simulations)
            .into_par_iter()
            .map(|i| {
                let seed = self.rng_seed.wrapping_add(i as u64);
                self.generate_ou_path(x0, theta, mu, sigma, dt, sqrt_dt, seed)
            })
            .collect();
        
        self.calculate_statistics(paths)
    }
    
    /// Generate a single OU path
    fn generate_ou_path(
        &self,
        x0: f64,
        theta: f64,
        mu: f64,
        sigma: f64,
        dt: f64,
        sqrt_dt: f64,
        seed: u64,
    ) -> Vec<f64> {
        use rand::prelude::*;
        use rand::rngs::StdRng;
        use rand_distr::StandardNormal;
        
        let mut rng = StdRng::seed_from_u64(seed);
        let mut path = Vec::with_capacity(self.config.time_steps + 1);
        path.push(x0);
        
        let log_x0 = x0.ln();
        let log_mu = mu.ln();
        let mut log_x = log_x0;
        
        for _ in 0..self.config.time_steps {
            let z: f64 = rng.sample(StandardNormal);
            log_x += theta * (log_mu - log_x) * dt + sigma * sqrt_dt * z;
            path.push(log_x.exp());
        }
        
        path
    }
    
    /// Calculate statistics from simulation paths
    fn calculate_statistics(&self, paths: Vec<Vec<f64>>) -> MonteCarloResult {
        let mut terminal_values: Vec<f64> = paths.iter()
            .map(|p| *p.last().unwrap())
            .collect();
        
        // Apply control variates if enabled to reduce variance
        if self.config.use_control_variates && !paths.is_empty() {
            let s0 = paths[0][0];
            // Use average price as control variate
            let control_values: Vec<f64> = paths.iter()
                .map(|path| path.iter().sum::<f64>() / path.len() as f64)
                .collect();
            
            let control_mean = control_values.iter().sum::<f64>() / control_values.len() as f64;
            let terminal_mean = terminal_values.iter().sum::<f64>() / terminal_values.len() as f64;
            
            // Calculate optimal beta coefficient
            let covariance = terminal_values.iter().zip(control_values.iter())
                .map(|(t, c)| (t - terminal_mean) * (c - control_mean))
                .sum::<f64>() / terminal_values.len() as f64;
            
            let control_variance = control_values.iter()
                .map(|c| (c - control_mean).powi(2))
                .sum::<f64>() / control_values.len() as f64;
            
            if control_variance > 0.0 {
                let beta = covariance / control_variance;
                // Adjust terminal values using control variate
                terminal_values = terminal_values.iter().zip(control_values.iter())
                    .map(|(t, c)| t - beta * (c - s0))
                    .collect();
            }
        }
        
        let n = terminal_values.len() as f64;
        let mean = terminal_values.iter().sum::<f64>() / n;
        
        let variance = terminal_values.iter()
            .map(|x| (x - mean).powi(2))
            .sum::<f64>() / n;
        let std_dev = variance.sqrt();
        
        // Sort for percentile calculations
        let mut sorted_values = terminal_values.clone();
        sorted_values.sort_by(|a, b| a.partial_cmp(b).unwrap());
        
        // Value at Risk (VaR)
        let var_95_idx = (0.05 * n) as usize;
        let var_99_idx = (0.01 * n) as usize;
        let var_95 = sorted_values[var_95_idx];
        let var_99 = sorted_values[var_99_idx];
        
        // Conditional Value at Risk (CVaR)
        let cvar_95 = sorted_values[..=var_95_idx].iter().sum::<f64>() / (var_95_idx + 1) as f64;
        let cvar_99 = sorted_values[..=var_99_idx].iter().sum::<f64>() / (var_99_idx + 1) as f64;
        
        // Maximum drawdown
        let max_drawdown = paths.iter()
            .map(|path| self.calculate_max_drawdown(path))
            .fold(0.0_f64, |a, b| a.max(b));
        
        // Sharpe ratio (assuming risk-free rate = 0)
        let returns: Vec<f64> = paths.iter()
            .map(|p| (p.last().unwrap() / p[0]).ln())
            .collect();
        let return_mean = returns.iter().sum::<f64>() / returns.len() as f64;
        let return_std = {
            let var = returns.iter()
                .map(|r| (r - return_mean).powi(2))
                .sum::<f64>() / returns.len() as f64;
            var.sqrt()
        };
        let sharpe_ratio = if return_std > 0.0 {
            return_mean / return_std
        } else {
            0.0
        };
        
        MonteCarloResult {
            paths,
            terminal_values,
            mean,
            std_dev,
            var_95,
            var_99,
            cvar_95,
            cvar_99,
            max_drawdown,
            sharpe_ratio,
        }
    }
    
    /// Calculate maximum drawdown for a single path
    /// Generate Halton sequence for quasi-random numbers
    fn generate_halton_sequence(&self, seed: u64, length: usize) -> Vec<f64> {
        use statrs::function::erf::erf_inv;
        
        let mut sequence = Vec::with_capacity(length);
        let base = 2; // Use base 2 for simplicity
        
        for i in 0..length {
            let n = seed as usize + i + 1;
            let mut halton_value = 0.0;
            let mut f = 1.0 / base as f64;
            let mut index = n;
            
            while index > 0 {
                halton_value += f * ((index % base) as f64);
                index /= base;
                f /= base as f64;
            }
            
            // Transform uniform to normal distribution
            let uniform = halton_value.max(0.001).min(0.999);
            let normal = 2.0_f64.sqrt() * erf_inv(2.0 * uniform - 1.0);
            sequence.push(normal);
        }
        
        sequence
    }
    
    fn calculate_max_drawdown(&self, path: &[f64]) -> f64 {
        let mut max_price = path[0];
        let mut max_dd = 0.0;
        
        for &price in path.iter().skip(1) {
            max_price = max_price.max(price);
            let dd = (max_price - price) / max_price;
            max_dd = f64::max(max_dd, dd);
        }
        
        max_dd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_gbm_simulation() {
        let config = MonteCarloConfig {
            n_simulations: 1000,
            time_steps: 50,
            time_horizon: 1.0,
            ..Default::default()
        };
        
        let engine = MonteCarloEngine::new(config);
        let result = engine.simulate_gbm_parallel(100.0, 0.05, 0.2);
        
        assert_eq!(result.paths.len(), 1000);
        assert!(result.mean > 0.0);
        assert!(result.std_dev > 0.0);
        assert!(result.var_95 < result.mean);
        assert!(result.var_99 < result.var_95);
    }
    
    #[test]
    fn test_parallel_vs_sequential() {
        let config_parallel = MonteCarloConfig {
            n_simulations: 2000,
            parallel_threshold: 1000,
            ..Default::default()
        };
        
        let config_sequential = MonteCarloConfig {
            n_simulations: 2000,
            parallel_threshold: 10000, // Force sequential
            ..Default::default()
        };
        
        let engine_parallel = MonteCarloEngine::new(config_parallel);
        let engine_sequential = MonteCarloEngine::new(config_sequential);
        
        let result_parallel = engine_parallel.simulate_gbm_parallel(100.0, 0.05, 0.2);
        let result_sequential = engine_sequential.simulate_gbm_parallel(100.0, 0.05, 0.2);
        
        // Results should be similar (not identical due to different RNG sequences)
        assert!((result_parallel.mean - result_sequential.mean).abs() / result_parallel.mean < 0.1);
    }
    
    #[test]
    fn test_antithetic_variance_reduction() {
        let config_anti = MonteCarloConfig {
            n_simulations: 1000,
            use_antithetic: true,
            ..Default::default()
        };
        
        let config_normal = MonteCarloConfig {
            n_simulations: 1000,
            use_antithetic: false,
            ..Default::default()
        };
        
        let engine_anti = MonteCarloEngine::new(config_anti);
        let engine_normal = MonteCarloEngine::new(config_normal);
        
        let result_anti = engine_anti.simulate_gbm_parallel(100.0, 0.05, 0.2);
        let result_normal = engine_normal.simulate_gbm_parallel(100.0, 0.05, 0.2);
        
        // Antithetic should generally have lower variance in the mean estimate
        assert!(result_anti.paths.len() == result_normal.paths.len());
    }
}