#![cfg(feature = "quant-lab")]
use crate::math::monte_carlo::MonteCarloEngine;
/// Stochastic model WebSocket broadcaster
/// Sends stochastic updates to frontend clients
use crate::math::stochastic::StochasticEngine;
use crate::websocket::outbound::WebSocketMessage;
use std::sync::Arc;
use tokio::sync::broadcast;
use tracing::error;

/// Broadcast stochastic update to all connected clients
pub async fn broadcast_stochastic_update(
    engine: Arc<StochasticEngine>,
    tx: &broadcast::Sender<String>,
    model: &str,
) {
    // Generate stochastic update based on model type
    let update = match model {
        "gbm" => engine.simulate_gbm(1.0), // 1 hour horizon
        "jump" => engine.simulate_jump_diffusion(1.0),
        "mean_reversion" => engine.simulate_mean_reversion(1.0),
        _ => engine.simulate_gbm(1.0), // Default to GBM
    };

    // Create WebSocket message
    let message = WebSocketMessage::StochasticUpdate {
        model: model.to_string(),
        current_price: update.current_price,
        drift: update.drift,
        volatility: update.volatility,
        jump_intensity: 0.0, // These will be added when model-specific fields are available
        jump_size: 0.0,
        mean_level: update.current_price,
        reversion_speed: 0.0,
        paths: update.paths.into_iter().take(100).collect(), // Send first 100 paths for visualization
        confidence_bands: update.confidence_bands,
        probabilities: update.probabilities,
    };

    // Broadcast to all clients
    if let Ok(json) = serde_json::to_string(&message) {
        if let Err(e) = tx.send(json) {
            error!("Failed to broadcast stochastic update: {}", e);
        }
    }
}

/// Broadcast Monte Carlo result directly
pub async fn broadcast_monte_carlo_result(
    result: crate::math::monte_carlo::MonteCarloResult,
    tx: &broadcast::Sender<String>,
    current_price: f64,
    drift: f64,
    volatility: f64,
) {
    use crate::math::stochastic::{ConfidenceBands, PricePath, ProbabilityDistribution};

    // Get a sample path to determine time steps
    let time_steps = if !result.paths.is_empty() {
        result.paths[0].len()
    } else {
        100
    };

    let paths: Vec<PricePath> = result
        .paths
        .into_iter()
        .take(100) // Send first 100 paths
        .map(|prices| {
            let n = prices.len();
            let times: Vec<f64> = (0..n).map(|i| i as f64 / n as f64).collect();
            PricePath { times, prices }
        })
        .collect();

    // Create time vector for confidence bands
    let times: Vec<f64> = (0..time_steps)
        .map(|i| i as f64 / time_steps as f64)
        .collect();

    // Create confidence bands using VaR (Value at Risk) metrics
    let confidence_bands = ConfidenceBands {
        times: times.clone(),
        upper_95: vec![current_price + result.var_95; time_steps],
        upper_68: vec![current_price + result.std_dev; time_steps],
        median: vec![result.mean; time_steps],
        lower_68: vec![current_price - result.std_dev; time_steps],
        lower_95: vec![current_price - result.var_95; time_steps],
    };

    // Create probability distribution with risk metrics
    let probabilities = ProbabilityDistribution {
        price_levels: result.terminal_values.clone(),
        probabilities: vec![
            1.0 / result.terminal_values.len() as f64;
            result.terminal_values.len()
        ],
        expected_value: result.mean,
        variance: result.std_dev * result.std_dev,
        skewness: 0.0,
        kurtosis: 0.0,
    };

    // Log important risk metrics
    tracing::debug!(
        "Monte Carlo Risk Metrics - VaR95: {:.2}, VaR99: {:.2}, CVaR95: {:.2}, CVaR99: {:.2}, Sharpe: {:.3}, Max DD: {:.2}%",
        result.var_95, result.var_99, result.cvar_95, result.cvar_99,
        result.sharpe_ratio, result.max_drawdown * 100.0
    );

    // Create WebSocket message
    let message = WebSocketMessage::StochasticUpdate {
        model: "monte_carlo".to_string(),
        current_price,
        drift,
        volatility,
        jump_intensity: 0.0,
        jump_size: 0.0,
        mean_level: result.mean,
        reversion_speed: 0.0,
        paths,
        confidence_bands,
        probabilities,
    };

    // Broadcast to all clients
    if let Ok(json) = serde_json::to_string(&message) {
        if let Err(e) = tx.send(json) {
            error!("Failed to broadcast Monte Carlo update: {}", e);
        }
    }
}

/// Broadcast Monte Carlo simulation update
pub async fn broadcast_monte_carlo_update(
    engine: Arc<MonteCarloEngine>,
    tx: &broadcast::Sender<String>,
    current_price: f64,
    drift: f64,
    volatility: f64,
) {
    // Run Monte Carlo simulation (GBM)
    let result = engine.simulate_gbm_parallel(current_price, drift, volatility);

    // Convert Monte Carlo paths to PricePath format
    use crate::math::stochastic::{ConfidenceBands, PricePath, ProbabilityDistribution};

    // Get a sample path to determine time steps
    let time_steps = if !result.paths.is_empty() {
        result.paths[0].len()
    } else {
        100
    };

    let paths: Vec<PricePath> = result
        .paths
        .into_iter()
        .take(100) // Send first 100 paths
        .map(|prices| {
            let n = prices.len();
            let times: Vec<f64> = (0..n).map(|i| i as f64 / n as f64).collect();
            PricePath { times, prices }
        })
        .collect();

    // Create time vector for confidence bands
    let times: Vec<f64> = (0..time_steps)
        .map(|i| i as f64 / time_steps as f64)
        .collect();

    // Create confidence bands using VaR (Value at Risk) metrics
    // var_95 represents the 5% VaR - the loss threshold that won't be exceeded with 95% confidence
    let confidence_bands = ConfidenceBands {
        times: times.clone(),
        upper_95: vec![current_price + result.var_95; time_steps],
        upper_68: vec![current_price + result.std_dev; time_steps],
        median: vec![result.mean; time_steps],
        lower_68: vec![current_price - result.std_dev; time_steps],
        lower_95: vec![current_price - result.var_95; time_steps],
    };

    // Create probability distribution with risk metrics
    let probabilities = ProbabilityDistribution {
        price_levels: result.terminal_values.clone(),
        probabilities: vec![
            1.0 / result.terminal_values.len() as f64;
            result.terminal_values.len()
        ],
        expected_value: result.mean,
        variance: result.std_dev * result.std_dev,
        skewness: 0.0, // Not calculated yet
        kurtosis: 0.0, // Not calculated yet
    };

    // Log important risk metrics
    tracing::debug!(
        "Monte Carlo Risk Metrics - VaR95: {:.2}, VaR99: {:.2}, CVaR95: {:.2}, CVaR99: {:.2}, Sharpe: {:.3}, Max DD: {:.2}%",
        result.var_95, result.var_99, result.cvar_95, result.cvar_99,
        result.sharpe_ratio, result.max_drawdown * 100.0
    );

    // Create WebSocket message with full Monte Carlo results
    let message = WebSocketMessage::StochasticUpdate {
        model: "monte_carlo".to_string(),
        current_price,
        drift,
        volatility,
        jump_intensity: 0.0,
        jump_size: 0.0,
        mean_level: result.mean,
        reversion_speed: 0.0,
        paths,
        confidence_bands,
        probabilities,
    };

    // Broadcast to all clients
    if let Ok(json) = serde_json::to_string(&message) {
        if let Err(e) = tx.send(json) {
            error!("Failed to broadcast Monte Carlo update: {}", e);
        }
    }
}

/// Periodic stochastic broadcast task
pub async fn start_stochastic_broadcasts(
    engine: Arc<StochasticEngine>,
    tx: broadcast::Sender<String>,
) {
    use crate::math::monte_carlo::MonteCarloConfig;
    use tokio::time::{interval, Duration};

    // Create Monte Carlo engine with config
    let config = MonteCarloConfig {
        n_simulations: 1000,
        time_steps: 100,
        time_horizon: 1.0, // 1 hour
        parallel_threshold: 100,
        use_sobol: false,
        use_antithetic: true,
        use_control_variates: true,
    };
    let mc_engine = Arc::new(MonteCarloEngine::new(config));

    // Broadcast every 30 seconds
    let mut interval = interval(Duration::from_secs(30));
    let models = ["gbm", "jump", "mean_reversion"];
    let mut model_index = 0;

    loop {
        let _ = interval.tick().await;

        // Get current parameters from engine
        let params = engine.get_parameters();

        // Cycle through different stochastic models
        let current_model = models[model_index % models.len()];
        model_index += 1;

        // Broadcast stochastic update for current model
        broadcast_stochastic_update(engine.clone(), &tx, current_model).await;

        // Broadcast Monte Carlo simulation with model-specific methods
        match current_model {
            "jump" => {
                // Use jump diffusion Monte Carlo
                let result = mc_engine.simulate_jump_diffusion_parallel(
                    params.current_price,
                    params.gbm_drift,
                    params.gbm_volatility,
                    params.jump_parameters.intensity,
                    params.jump_parameters.mean_size,
                    params.jump_parameters.volatility,
                );
                broadcast_monte_carlo_result(
                    result,
                    &tx,
                    params.current_price,
                    params.gbm_drift,
                    params.gbm_volatility,
                )
                .await;
            }
            "mean_reversion" => {
                // Use Ornstein-Uhlenbeck Monte Carlo
                let result = mc_engine.simulate_ou_parallel(
                    params.current_price,
                    params.mean_reversion.mu,    // mean level
                    params.mean_reversion.theta, // reversion speed
                    params.mean_reversion.sigma, // volatility
                );
                broadcast_monte_carlo_result(
                    result,
                    &tx,
                    params.current_price,
                    params.gbm_drift,
                    params.gbm_volatility,
                )
                .await;
            }
            _ => {
                // Default to GBM
                broadcast_monte_carlo_update(
                    mc_engine.clone(),
                    &tx,
                    params.current_price,
                    params.gbm_drift,
                    params.gbm_volatility,
                )
                .await;
            }
        }
    }
}
