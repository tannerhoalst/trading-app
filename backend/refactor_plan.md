# Backend Refactor Plan (Jane Street-grade)

Goal: make correctness, determinism, and operational safety first-class; then optimize performance. The plan is sequenced to stabilize data integrity before deeper refactors.

## Why a separate plan file?
Yes. Keeping this plan in-repo makes the refactor auditable, helps align contributors, and provides a durable checklist for milestones and reviews.

## Guiding principles
- Determinism over cleverness: every ingestion path should be explainable and testable.
- No hidden globals: dependency injection and explicit lifecycle.
- Data integrity first, performance second.
- Every endpoint and stream is observable (metrics + logs + health).

## Phase 0: Baseline and contracts (1-2 days)
1) Define data contracts and invariants
   - Document trade schema, candle schema, and message contracts in `backend/README.md`.
   - Define invariants for the buffer (ordering, dedup, relative ranges).
2) Freeze external behavior
   - Capture current REST + WS responses and validate in snapshot tests.
3) Add a minimal test harness
   - Integration tests for `/api/status` and `/api/trades/range`.

## Phase 1: Correctness and data integrity (3-5 days)
4) Unify historical data sources
   - Choose a single historical fetcher and endpoint family.
   - Remove duplicate fetchers or make them strict spot vs futures with explicit selection.
5) Fix gap filling and reconciliation
   - Ensure gap fill uses the same market type as the stream.
   - Add idempotency safeguards and bounds (max backfill window).
6) Buffer invariants
   - Make `RollingWeeklyData.data` private.
   - Add explicit APIs for open interest updates and recalculation.
   - Add property tests for relative range recomputation.

## Phase 2: State management and lifecycle (3-4 days)
7) Remove global singletons
   - Introduce `AppContext` with storage, metrics, breakers, and channels.
   - Pass `AppContext` through constructors instead of `OnceCell` fallbacks.
8) Clarify runtime model
   - One Tokio runtime; remove nested runtimes in CLI paths.
   - Centralize shutdown and task cancellation.

## Phase 3: Storage and persistence (4-6 days)
9) Make storage configuration real
   - Wire `buffer_size`, `flush_interval`, and `data_dir` from config.
10) Make storage durable
   - Explicit flush policy, error propagation, and optional fsync.
   - Consider binary format or messagepack for size and speed.
11) Separate writer thread from reader paths
   - Dedicated writer task with bounded channel and backpressure.
   - Avoid synchronous file I/O in request paths.

## Phase 4: API + streaming architecture (4-6 days)
12) Add pagination and bounds to REST
   - `limit`, `cursor`, `max_window` with explicit errors.
13) WebSocket backpressure policy
   - Define policy: drop old, drop new, or disconnect slow clients.
   - Monitor lag and emit metrics on drops.
14) Ingestion pipeline separation
   - Stream -> decode -> validate -> persist -> aggregate -> broadcast.
   - Use bounded channels with clear capacity.

## Phase 5: Observability and health (2-3 days)
15) Fix metrics correctness
   - Use accurate CPU metrics, not load average.
   - Report buffer size and storage size from actual sources.
16) Health endpoints
   - Fail readiness if storage is unavailable or lagging.

## Phase 6: Security and operations (2-4 days)
17) Add auth for admin/metrics
   - Token or mTLS for `/admin` and `/metrics`.
18) Configuration hardening
   - Bind to `127.0.0.1` by default, configurable override.
19) TLS and ingress expectations
   - Document required reverse proxy or enable TLS directly.

## Phase 7: Testing and validation (ongoing)
20) Integration tests
   - Stream ingestion tests with recorded payloads.
21) Failure-mode tests
   - Simulate websocket disconnects and rate limits.
22) Performance checks
   - Basic throughput benchmarks and memory profile.

## Acceptance criteria (summary)
- No silent fallbacks: missing dependencies are fatal at startup.
- All storage errors surface to callers and dashboards.
- REST endpoints are bounded and consistently paginated.
- WebSocket lag is observable and handled explicitly.
- Backfill uses correct market source and is reproducible.

## Optional stretch goals
- Multi-symbol support with per-symbol pipelines.
- Replay mode for deterministic debugging.
- Structured binary storage with versioned schemas.
