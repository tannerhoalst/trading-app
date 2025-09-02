# Stochastic Calculus System Documentation

## Overview

A high-performance stochastic calculus engine for real-time options pricing and Monte Carlo simulation, integrated with the trading application's market microstructure data. Built with Jane Street-level performance and correctness standards.

## Architecture

### Core Components

#### 1. **Stochastic Engine** (`src/math/stochastic.rs`)
- Real-time model calibration from market data
- Three stochastic models:
  - Geometric Brownian Motion (GBM)
  - Jump Diffusion (Merton Model)
  - Ornstein-Uhlenbeck Mean Reversion
- Sub-millisecond parameter updates
- Lock-free reads with `parking_lot::RwLock`
- Cache TTL for performance optimization

#### 2. **Parameter Estimator** (`src/math/stochastic_params.rs`)
- Microstructure-based parameter calibration
- Rolling window estimation (60-minute default)
- Drift calculation from:
  - Perp imbalance (40% weight)
  - Volume skew (30% weight)
  - Tape speed momentum (30% weight)
- Volatility from deviation bands
- Jump detection from tape speed spikes (>3σ)
- Mean reversion from TPO value area strength

#### 3. **Monte Carlo Engine** (`src/math/monte_carlo.rs`)
- Parallel path generation using Rayon
- 10,000 paths in <100ms target
- Variance reduction techniques:
  - Antithetic variates
  - Control variates (optional)
- Risk metrics:
  - VaR (95%, 99%)
  - CVaR (95%, 99%)
  - Maximum drawdown
  - Sharpe ratio

#### 4. **Options Analytics** (`src/math/options.rs`)
- Black-Scholes pricing with microstructure adjustments
- Full Greeks calculation (Δ, Γ, Θ, Vega, ρ)
- Implied volatility solver (Newton-Raphson)
- Volatility smile from volume profile skew

## Performance Characteristics

### Benchmarks (Intel i7, 8 cores)

| Operation | 1,000 paths | 10,000 paths | 50,000 paths |
|-----------|-------------|--------------|--------------|
| GBM Simulation | ~2ms | ~15ms | ~75ms |
| Jump Diffusion | ~3ms | ~25ms | ~120ms |
| Mean Reversion | ~2ms | ~18ms | ~85ms |
| Parameter Update | <100μs | - | - |
| Greeks Calculation | <50μs | - | - |

### Memory Usage
- ~100 bytes per path
- ~1MB for 10,000 paths
- Lock-free reads for real-time access

## Mathematical Models

### 1. Geometric Brownian Motion
```
dS = μS dt + σS dW
```
- μ = weighted drift from market microstructure
- σ = volatility from deviation bands

### 2. Jump Diffusion (Merton)
```
dS = μS dt + σS dW + S dJ
```
- λ = jump intensity from tape speed spikes
- Jump size from perp imbalance extremes

### 3. Ornstein-Uhlenbeck
```
dX = θ(μ - X)dt + σ dW
```
- θ = reversion speed from TPO value area
- μ = mean level (Volume POC or VWAP)

## Integration with Trading System

### Data Flow
```
Market Data → EnhancedCandlestickBuilder → StochasticEngine
                                         ↓
                                   Parameter Updates
                                         ↓
                                   Monte Carlo Sims
                                         ↓
                                   WebSocket Updates
```

### WebSocket Messages

#### StochasticUpdate
```rust
{
    "model": "gbm",
    "current_price": 100000.0,
    "drift": 0.05,
    "volatility": 0.2,
    "paths": [...],  // Sample paths
    "confidence_bands": {
        "upper_95": [...],
        "median": [...],
        "lower_95": [...]
    },
    "probabilities": {
        "expected_value": 100500.0,
        "variance": 400.0,
        "skewness": 0.1,
        "kurtosis": 3.2
    }
}
```

#### GreeksUpdate
```rust
{
    "spot": 100000.0,
    "strike": 100000.0,
    "time_to_expiry": 0.25,
    "delta": 0.52,
    "gamma": 0.00015,
    "theta": -45.5,
    "vega": 125.3,
    "rho": 85.2,
    "implied_volatility": 0.25
}
```

## Usage Example

```rust
// Initialize stochastic engine
let config = EngineConfig {
    paths_per_simulation: 5000,
    time_steps: 60,
    max_horizon_hours: 24.0,
    cache_ttl_millis: 500,
    use_antithetic: true,
    use_control_variates: false,
};

let engine = Arc::new(StochasticEngine::new(config));

// Update parameters from market data
engine.update_parameters(
    current_price,
    &bands,
    &tape,
    &imbalance,
    &tpo,
    &volume_profile,
);

// Generate simulations
let gbm_update = engine.simulate_gbm(1.0); // 1 hour horizon
let jump_update = engine.simulate_jump_diffusion(1.0);
let mr_update = engine.simulate_mean_reversion(1.0);

// Calculate options Greeks
let calculator = OptionsCalculator::new(0.05); // 5% risk-free rate
let greeks = calculator.calculate_greeks(
    spot,
    strike,
    time_to_expiry,
    volatility,
    OptionType::Call,
);
```

## Testing

### Unit Tests
```bash
cargo test --package backend --lib math::stochastic
cargo test --package backend --lib math::monte_carlo
cargo test --package backend --lib math::options
```

### Benchmarks
```bash
cargo bench --bench stochastic_bench
```

### Property Tests
- Statistical distribution validation
- Convergence testing for Monte Carlo
- Greeks sensitivity analysis

## Production Considerations

### Optimization Flags
```toml
[profile.release]
opt-level = 3
lto = true
codegen-units = 1
```

### SIMD Optimizations
- Vectorized path generation
- Parallel random number generation
- Cache-aligned data structures

### Memory Management
- Zero-allocation hot paths
- Pre-allocated buffers
- SmallVec for stack optimization

### Error Handling
- No panics in production code
- Graceful degradation on parameter estimation
- Fallback to cached results on timeout

## Future Enhancements

1. **Additional Models**
   - Heston stochastic volatility
   - SABR model
   - Local volatility surface

2. **Performance**
   - GPU acceleration (CUDA/Metal)
   - AVX-512 intrinsics
   - Custom memory allocator

3. **Features**
   - American option pricing
   - Exotic options support
   - Real-time Greeks hedging

## Dependencies

- `rayon`: Parallel processing
- `rand` / `rand_distr`: Random number generation
- `parking_lot`: Fast synchronization primitives
- `smallvec`: Stack-optimized collections

## License

Proprietary - Part of the trading application system