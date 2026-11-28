//! Bitcoin market collection, historical reconstruction, and dashboard services.
pub mod api;
pub mod app;
pub mod circuit_breaker;
pub mod config;
pub mod domain;
pub mod error;
pub mod exchanges;
pub mod health;
pub mod history;
pub mod indicators;
pub mod ingestion;
pub mod metrics;
pub mod rate_limiter;
pub mod storage;

pub mod research;

pub mod features;

pub mod orderbook;
