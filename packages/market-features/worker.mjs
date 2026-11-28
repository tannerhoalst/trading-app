#!/usr/bin/env node
// Private, bounded stdin/stdout protocol. No HTTP listener, browser dependency, or credentials.
import { createInterface } from 'node:readline';
import { readFile } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { FEATURE_FILES, FEATURE_SCHEMA_VERSION, storedRowToBar } from './index.js';
import { TIMEFRAMES, PRICE_HISTORY_MINUTES, WINDOW_POLICY } from './contract.js';
import { encodeChartBar, CHART_BAR_ENCODING } from './wire.js';
import { windowBounds } from './window.js';
import { IncrementalChart } from './incrementalChart.js';

const [major, minor] = process.versions.node.split('.').map(Number);
if (!(major === 22 && minor >= 13 || major >= 24)) throw new Error('Feature publisher requires Node 22.13+ or 24+');
const artifact = createHash('sha256').update(Buffer.concat(await Promise.all(
    FEATURE_FILES.map((name) => readFile(new URL(name, import.meta.url)))
))).digest('hex');
const rows = new Map(), minutes = new Map(), views = new Map();
let symbol = null, sequence = 0;
let previousCutoffMinute, latest, latestClosed;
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
    if (request.reset) {
        rows.clear();
        minutes.clear();
        views.clear();
        previousCutoffMinute = undefined;
    }
    const changed = new Set();
    const bounds = windowBounds(request.now_ms);
    const cutoffMoved = bounds.input_to_ms !== previousCutoffMinute;
    const incoming = new Set();
    for (const row of request.rows) {
        const minute = storedRowToBar(row);
        rows.set(minute.time, minute);
        incoming.add(minute.time);
    }
    if (cutoffMoved) { latest = undefined; latestClosed = undefined; }
    for (const time of cutoffMoved ? rows.keys() : incoming) {
        if (time < bounds.input_from_ms) {
            rows.delete(time);
            if (minutes.delete(time)) changed.add(time);
        } else if (time < bounds.input_to_ms) {
            if (!minutes.has(time) || incoming.has(time)) changed.add(time);
            minutes.set(time, rows.get(time));
            latest = Math.max(latest ?? time, time);
            if (time + 60_000 <= request.now_ms) latestClosed = Math.max(latestClosed ?? time, time);
        } else if (minutes.delete(time)) changed.add(time);
    }
    previousCutoffMinute = bounds.input_to_ms;
    if (rows.size > PRICE_HISTORY_MINUTES) throw new Error('Feature retention exceeded');
    for (const frame of views.keys()) if (!request.timeframes.includes(frame)) views.delete(frame);
    const snapshot = { schema_version: 2, feature_schema_version: FEATURE_SCHEMA_VERSION, symbol,
        as_of_ms: request.now_ms, available_through_ms: request.available_at_ms,
        feed_health: request.feed_health, through_sequence: sequence, journal_hash: request.journal_hash };
    // Per-timeframe records bound the IPC frame size even when several views are requested.
    for (const timeframe of request.timeframes) {
        const cached = views.get(timeframe);
        const view = cached?.view ?? new IncrementalChart(timeframe);
        const frame = view.update(minutes, cached ? changed : minutes.keys(), snapshot, latest, latestClosed);
        const updates = [], removed = [];
        let byTime = cached?.byTime;
        if (frame.bars !== cached?.bars) {
            byTime = new Map();
            for (const bar of frame.bars) {
                byTime.set(bar.time, bar);
                if (bar !== cached?.byTime.get(bar.time)) updates.push(encodeChartBar(bar));
            }
            if (cached) for (const time of cached.byTime.keys()) if (!byTime.has(time)) removed.push(time);
        }
        const sameOverlays = cached && frame.us_session_ranges === cached.sessions;
        views.set(timeframe, { view, bars: frame.bars, byTime, requestId: request.request_id,
            sessions: frame.us_session_ranges });
        const result = { request_id: request.request_id, feature_artifact_sha256: artifact,
            symbol, through_sequence: sequence, journal_hash: request.journal_hash,
            durable_available_at_ms: request.available_at_ms, input_cutoff_ms: request.now_ms,
            window_policy: WINDOW_POLICY, bar_encoding: CHART_BAR_ENCODING,
            input_from_ms: bounds.input_from_ms, node_version: process.version, ...frame,
            base_request_id: cached?.requestId ?? null, removed, bars: updates };
        if (sameOverlays) {
            delete result.us_session_ranges;
        }
        result.feature_ready_at_ms = Math.max(Date.now(), request.now_ms);
        const output = JSON.stringify(result);
        if (Buffer.byteLength(output) > 64 * 1024 * 1024) throw new Error('Feature output exceeds limit');
        if (!process.stdout.write(output + '\n')) await once(process.stdout, 'drain');
    }
}
