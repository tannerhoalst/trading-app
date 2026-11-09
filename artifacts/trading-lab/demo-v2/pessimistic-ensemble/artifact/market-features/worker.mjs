#!/usr/bin/env node
// Private, bounded stdin/stdout protocol. No HTTP listener, browser dependency, or credentials.
import { createInterface } from 'node:readline';
import { readFile } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { FEATURE_FILES, FEATURE_SCHEMA_VERSION } from './index.js';
import { TIMEFRAMES, PRICE_HISTORY_MINUTES, WINDOW_POLICY } from './contract.js';
import { encodeChartBar, CHART_BAR_ENCODING } from './wire.js';
import { windowBounds } from './window.js';
import { chartFeatures } from './chart.js';

const [major, minor] = process.versions.node.split('.').map(Number);
if (!(major === 22 && minor >= 13 || major >= 24)) throw new Error('Feature publisher requires Node 22.13+ or 24+');
const artifact = createHash('sha256').update(Buffer.concat(await Promise.all(
    FEATURE_FILES.map((name) => readFile(new URL(name, import.meta.url)))
))).digest('hex');
const rows = new Map();
let symbol = null, sequence = 0;
for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
    if (Buffer.byteLength(line) > 64 * 1024 * 1024) throw new Error('Feature input exceeds limit');
    const request = JSON.parse(line);
    if (request.schema_version !== 2 || request.feature_artifact_sha256 !== artifact ||
        !Number.isSafeInteger(request.through_sequence) || request.through_sequence < sequence ||
        (symbol && request.symbol !== symbol) || !Array.isArray(request.timeframes) ||
        request.timeframes.some((frame) => !TIMEFRAMES[frame]) || request.timeframes.length > 7)
        throw new Error('Invalid feature input contract');
    symbol = request.symbol;
    sequence = request.through_sequence;
    if (request.reset) rows.clear();
    for (const row of request.rows) rows.set(row.candle_open_time, row);
    for (const time of rows.keys()) if (time < request.from_secs) rows.delete(time);
    if (rows.size > PRICE_HISTORY_MINUTES) throw new Error('Feature retention exceeded');
    const snapshot = { schema_version: 2, feature_schema_version: FEATURE_SCHEMA_VERSION, symbol,
        as_of_ms: request.now_ms, available_through_ms: request.available_at_ms,
        feed_health: request.feed_health, through_sequence: sequence, journal_hash: request.journal_hash, rows: [...rows.values()] };
    // Per-timeframe records bound the IPC frame size even when several views are requested.
    for (const timeframe of request.timeframes) {
        const result = { request_id: request.request_id, feature_artifact_sha256: artifact,
            symbol, through_sequence: sequence, journal_hash: request.journal_hash,
            durable_available_at_ms: request.available_at_ms, input_cutoff_ms: request.now_ms,
            window_policy: WINDOW_POLICY, bar_encoding: CHART_BAR_ENCODING,
            input_from_ms: windowBounds(request.now_ms).input_from_ms, node_version: process.version, ...chartFeatures(snapshot, timeframe, request.now_ms) };
        result.bars = result.bars.map(encodeChartBar);
        result.feature_ready_at_ms = Math.max(Date.now(), request.now_ms);
        const output = JSON.stringify(result);
        if (Buffer.byteLength(output) > 64 * 1024 * 1024) throw new Error('Feature output exceeds limit');
        if (!process.stdout.write(output + '\n')) await once(process.stdout, 'drain');
    }
}
