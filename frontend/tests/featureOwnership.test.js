import test from 'node:test';
import assert from 'node:assert/strict';
import { readdir, readFile } from 'node:fs/promises';
import { join } from 'node:path';

test('production UI has no feature engine imports or calculation fallbacks', async () => {
	const root = new URL('../src/', import.meta.url);
	const files = await readdir(root, { recursive: true });
	for (const file of files.filter((f) => /\.(js|svelte)$/.test(f))) {
		const source = await readFile(join(root.pathname, file), 'utf8');
		assert.doesNotMatch(
			source,
			/packages\/market-features\/(?:index|chart|rollingBands|rollingCvd|sequentialVwap|timeframes|usSessionRange)\.js/,
			file
		);
		assert.doesNotMatch(
			source,
			/\b(?:buildFeatureBars|calculateSequentialVwaps|calculateUsSessionRanges|rollingCvd|aggregateCandles)\s*\(/,
			file
		);
	}
});
