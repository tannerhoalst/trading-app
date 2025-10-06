# Quant Lab Modules

The quantitative research utilities (Monte Carlo engines, stochastic broadcasters,
TPO/volume profile analytics) are now opt-in via the `quant-lab` cargo feature.

They are excluded from production builds by default to keep the Raspberry Pi
collector lean. Enable them only when actively experimenting:

```bash
cargo run --features quant-lab
```

or run the lab benchmarks explicitly:

```bash
cargo bench --features quant-lab stochastic_bench
```

Keeping these modules behind a feature flag allows us to iterate in a separate
sandbox without carrying unused code paths (or extra dependencies) in the
production binary.
