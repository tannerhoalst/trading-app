# Market-data acceptance evidence

The coordinated local release serves http://127.0.0.1:3000/ and collects BTCUSDT in service mode.

- `tests.json`: 194 backend, 123 frontend, 5 causal feature, and 28 browser tests passed; fmt, clippy, types, lint, and builds passed.
- `smoke/report.json` and `final-smoke/report.json`: two 600-second collection runs passed, each with 121 observations and approximately 31 ms maximum observed raw receipt-to-commit p99.
- `recovery.json`: the final binary survived an isolated full-process SIGKILL; acknowledged raw/minute prefixes survived, restored snapshot bytes matched, and two feature exports were identical.
- `headless.json`: 65 compact, content-addressed decision snapshots in 30 seconds; every file hash verified.
- `dashboard.json`: deployed dashboard rendered without JavaScript errors.
- `deployment.json` and `release.json`: running process and backend/frontend artifact identities.
- `summary.json`: run-specific binary hashes, ongoing extended-soak location, and limitations.

The final 24-hour soak is running under `logs/acceptance/extended-20261108/`; it has not passed yet. The two short runs precede the final numeric-input guard and exact range-boundary correction. The final binary passed the full unit/integration suite and isolated crash/restore/export test. Full venue coverage and trading execution readiness remain separate gates.

Numerical features now share one package. Browser feature execution remains in place until a server-side feature publisher replaces it; rendering calculations remain local.
