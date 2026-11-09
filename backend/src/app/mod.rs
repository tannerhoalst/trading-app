mod cli;
mod collection;
pub mod lifecycle;
mod logging;
pub mod market;
mod monitoring;
mod persistence;
pub(crate) mod registry;
/// Application startup and shutdown.
pub mod runtime;
mod state;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) fn test_market(directory: &std::path::Path) -> std::sync::Arc<market::MarketContext> {
    let mut config = crate::config::Config::default();
    config.storage.data_dir = directory.to_owned();
    let app = state::AppContext::new(
        config,
        std::sync::Arc::new(crate::metrics::MetricsCollector::new()),
    )
    .unwrap();
    app.market_context(&lifecycle::TaskSupervisor::new())
}

#[cfg(test)]
mod service_acceptance;
