use backend::math::monte_carlo::{MonteCarloEngine, MonteCarloConfig};
use backend::math::options::{OptionsCalculator, OptionType};
use backend::math::stochastic::{StochasticEngine, EngineConfig};
use backend::math::stochastic_params::StochasticParameters;
use backend::math::types::{DeviationBand, PerpImbalance, TapeSpeed, TpoSummary, VolumeProfileSummary};
use criterion::{black_box, criterion_group, criterion_main, Criterion, BenchmarkId};

fn benchmark_monte_carlo(c: &mut Criterion) {
    let mut group = c.benchmark_group("monte_carlo");
    
    // Test different simulation sizes
    for n_paths in [1000, 5000, 10000, 50000].iter() {
        let config = MonteCarloConfig {
            n_simulations: *n_paths,
            time_steps: 100,
            time_horizon: 1.0,
            parallel_threshold: 1000,
            use_sobol: false,
            use_antithetic: true,
            use_control_variates: false,
        };
        
        let engine = MonteCarloEngine::new(config);
        
        group.bench_with_input(
            BenchmarkId::new("gbm_parallel", n_paths),
            n_paths,
            |b, _| {
                b.iter(|| {
                    engine.simulate_gbm_parallel(
                        black_box(100000.0),
                        black_box(0.05),
                        black_box(0.2),
                    )
                })
            },
        );
        
        group.bench_with_input(
            BenchmarkId::new("jump_diffusion", n_paths),
            n_paths,
            |b, _| {
                b.iter(|| {
                    engine.simulate_jump_diffusion_parallel(
                        black_box(100000.0),
                        black_box(0.05),
                        black_box(0.2),
                        black_box(0.1),
                        black_box(0.0),
                        black_box(0.01),
                    )
                })
            },
        );
    }
    
    group.finish();
}

fn benchmark_options_greeks(c: &mut Criterion) {
    let calc = OptionsCalculator::new(0.05);
    
    c.bench_function("black_scholes_call", |b| {
        b.iter(|| {
            calc.black_scholes(
                black_box(100000.0),
                black_box(100000.0),
                black_box(0.25),
                black_box(0.3),
                black_box(OptionType::Call),
            )
        })
    });
    
    c.bench_function("calculate_all_greeks", |b| {
        b.iter(|| {
            calc.calculate_greeks(
                black_box(100000.0),
                black_box(100000.0),
                black_box(0.25),
                black_box(0.3),
                black_box(OptionType::Call),
            )
        })
    });
    
    c.bench_function("implied_volatility", |b| {
        b.iter(|| {
            calc.implied_volatility(
                black_box(100000.0),
                black_box(100000.0),
                black_box(0.25),
                black_box(12500.0),
                black_box(OptionType::Call),
            )
        })
    });
}

fn benchmark_stochastic_updates(c: &mut Criterion) {
    let config = EngineConfig {
        paths_per_simulation: 5000,
        time_steps: 60,
        max_horizon_hours: 24.0,
        cache_ttl_millis: 500,
        use_antithetic: true,
        use_control_variates: false,
    };
    
    let engine = StochasticEngine::new(config);
    
    // Setup test data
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
    
    // Update parameters
    engine.update_parameters(
        100000.0,
        &bands,
        &tape,
        &imbalance,
        &tpo,
        &volume_profile,
    );
    
    c.bench_function("stochastic_gbm_simulation", |b| {
        b.iter(|| {
            engine.simulate_gbm(black_box(1.0))
        })
    });
    
    c.bench_function("stochastic_jump_diffusion", |b| {
        b.iter(|| {
            engine.simulate_jump_diffusion(black_box(1.0))
        })
    });
    
    c.bench_function("stochastic_mean_reversion", |b| {
        b.iter(|| {
            engine.simulate_mean_reversion(black_box(1.0))
        })
    });
    
    c.bench_function("parameter_update", |b| {
        b.iter(|| {
            engine.update_parameters(
                black_box(100100.0),
                black_box(&bands),
                black_box(&tape),
                black_box(&imbalance),
                black_box(&tpo),
                black_box(&volume_profile),
            )
        })
    });
}

fn benchmark_parameter_estimation(c: &mut Criterion) {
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
    
    c.bench_function("parameter_estimation", |b| {
        b.iter(|| {
            params.update_from_market_data(
                black_box(100100.0),
                black_box(&bands),
                black_box(&tape),
                black_box(&imbalance),
                black_box(&tpo),
                black_box(&volume_profile),
            )
        })
    });
}

criterion_group!(
    benches,
    benchmark_monte_carlo,
    benchmark_options_greeks,
    benchmark_stochastic_updates,
    benchmark_parameter_estimation
);
criterion_main!(benches);