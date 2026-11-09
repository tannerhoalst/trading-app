#!/usr/bin/env node
import { readFile, mkdir, writeFile } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { resolve, join } from 'node:path';
import { decisionFromSnapshot, decisionVector, FeatureEngine, FEATURE_FILES } from './index.js';

const [mode, input, output, timeframe = '5m'] = process.argv.slice(2);
const sha = (bytes) => createHash('sha256').update(bytes).digest('hex');
const artifact = sha(Buffer.concat(await Promise.all(FEATURE_FILES.map((name) => readFile(new URL(name, import.meta.url))))));
async function save(decision, directory) {
    const value = mode === 'follow' ? decisionVector(decision) : decision;
    const bytes = JSON.stringify({ ...value, feature_artifact_sha256: artifact, node_version: process.version });
    const id = sha(bytes);
    await mkdir(directory, { recursive: true });
    const file = join(directory, `${id}.json`);
    try { await writeFile(file, bytes, { flag: 'wx', flush: true }); }
    catch (error) { if (error.code !== 'EEXIST' || await readFile(file, 'utf8') !== bytes) throw error; }
    console.log(JSON.stringify({ decision_id: id, path: resolve(file), through_sequence: decision.through_sequence }));
}
async function get(url) {
    const response = await fetch(url, { signal: AbortSignal.timeout(30_000) });
    if (!response.ok) throw new Error(`Research API ${response.status}`);
    return response.json();
}
if (mode === 'snapshot' && input && output) {
    const bytes = await readFile(join(input, 'snapshot.json'));
    const manifest = JSON.parse(await readFile(join(input, 'manifest.json'), 'utf8'));
    if (sha(bytes) !== manifest.content_sha256 || manifest.feature_artifact_sha256 !== artifact)
        throw new Error('Dataset content or feature artifact differs from the pinned manifest');
    await save(decisionFromSnapshot(JSON.parse(bytes), timeframe), output);
} else if (mode === 'follow' && input && output) {
    // input is the market API base, e.g. http://127.0.0.1:3000/api/markets/BTCUSDT.
    // Consumers retain these immutable decisions even when later revisions improve history.
    const at = Date.now();
    const snapshot = await get(`${input}/research/as-of?at_ms=${at}&from_ms=${at - 30 * 86_400_000}&to_ms=${at + 60_000}`);
    if (snapshot.feature_artifact_sha256 !== artifact) throw new Error("Server and consumer feature artifacts differ");
    const engine = new FeatureEngine(snapshot);
    await save(engine.decision(at, timeframe), output);
    for (;;) {
        const page = await get(`${input}/research/revisions?after=${engine.sequence}&limit=16`);
        for (const record of page.records) {
            if (!engine.apply(record)) continue;
            await save(engine.decision(undefined, timeframe), output);
        }
        if (page.next_cursor === page.committed_through) await new Promise((r) => setTimeout(r, 1000));
    }
} else {
    throw new Error('Usage: node packages/market-features/cli.mjs snapshot DATASET_DIR OUTPUT_DIR [5m] | follow MARKET_API_BASE OUTPUT_DIR [5m]');
}
