import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const workflow = readFileSync(
	new URL('../../.github/workflows/dependabot-automerge.yml', import.meta.url),
	'utf8'
);
const script = workflow
	.split('          script: |\n')[1]
	.split('\n')
	.map((line) => line.replace(/^ {12}/, ''))
	.join('\n');
const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const execute = new AsyncFunction('github', 'context', 'core', 'process', script);

async function simulate(options = {}) {
	const type = options.type ?? 'version-update:semver-patch';
	const dependencies = options.dependencies ?? [
		{ updateType: type, prevVersion: '1.0.0', newVersion: '1.0.1' }
	];
	const pr = {
		state: 'open',
		head: { sha: 'tested-head' },
		base: { ref: 'main' },
		number: 7,
		node_id: 'PR_7',
		...options.pr
	};
	const mutations = [];
	const notices = [];
	const rules = options.rules ?? [
		{
			type: 'required_status_checks',
			parameters: {
				strict_required_status_checks_policy: true,
				required_status_checks: ['backend', 'frontend', 'dependency-audit'].map((context) => ({
					context
				}))
			}
		}
	];
	await execute(
		{
			rest: {
				pulls: { get: async () => ({ data: pr }), listFiles() {} },
				repos: {
					get: async () => ({
						data: { allow_auto_merge: true, allow_squash_merge: true, ...options.repository }
					})
				}
			},
			paginate: async (endpoint) =>
				typeof endpoint === 'string'
					? rules
					: (options.files ?? [{ filename: 'frontend/package-lock.json', status: 'modified' }]),
			graphql: async (query, variables) => mutations.push({ query, variables })
		},
		{
			repo: { owner: 'owner', repo: 'repo' },
			payload: { pull_request: { number: 7, head: { sha: 'tested-head' } } }
		},
		{ notice: (message) => notices.push(message) },
		{
			env: {
				UPDATE_TYPE: type,
				PACKAGE_ECOSYSTEM: options.ecosystem ?? 'npm_and_yarn',
				DEPENDENCIES: JSON.stringify(dependencies)
			}
		}
	);
	return { mutations, notices };
}

test('compatible npm and Cargo updates queue native auto-merge behind required checks', async () => {
	for (const ecosystem of ['npm_and_yarn', 'cargo']) {
		const { mutations } = await simulate({ ecosystem });
		assert.equal(mutations.length, 1);
		assert.match(mutations[0].query, /enablePullRequestAutoMerge/);
		assert.deepEqual(mutations[0].variables, { id: 'PR_7' });
	}
});

test('auto-merge remains off without strict required checks or repository opt-in', async () => {
	for (const options of [
		{ rules: [] },
		{
			rules: [
				{
					type: 'required_status_checks',
					parameters: {
						strict_required_status_checks_policy: true,
						required_status_checks: [{ context: 'frontend' }]
					}
				}
			]
		},
		{
			rules: [
				{
					type: 'required_status_checks',
					parameters: {
						strict_required_status_checks_policy: false,
						required_status_checks: ['backend', 'frontend', 'dependency-audit'].map((context) => ({
							context
						}))
					}
				}
			]
		},
		{ repository: { allow_auto_merge: false } },
		{ repository: { allow_squash_merge: false } }
	]) {
		const { mutations, notices } = await simulate(options);
		assert.equal(mutations.length, 0);
		assert.equal(notices.length, 1);
	}
});

test('manual-review changes disable previously queued auto-merge', async () => {
	for (const options of [
		{ type: 'version-update:semver-major' },
		{ ecosystem: 'github_actions' },
		{ dependencies: [] },
		{ dependencies: [{ updateType: 'unknown' }] },
		{ dependencies: [{ updateType: 'version-update:semver-minor', prevVersion: '0.3.0' }] },
		{ files: [{ filename: 'frontend/src/app.css', status: 'modified' }] },
		{ files: [{ filename: 'frontend/package.json', status: 'removed' }] },
		{ files: [{ filename: '.github/workflows/ci.yml', status: 'modified' }] },
		{ rules: [] }
	]) {
		const { mutations } = await simulate({ ...options, pr: { auto_merge: {} } });
		assert.equal(mutations.length, 1);
		assert.match(mutations[0].query, /disablePullRequestAutoMerge/);
	}
});

test('stale workflow events cannot queue merges, and privileged workflow never checks out PR code', async () => {
	const { mutations } = await simulate({ pr: { head: { sha: 'newer-head' } } });
	assert.equal(mutations.length, 0);
	assert.doesNotMatch(workflow, /uses: actions\/checkout|^\s+run:/m);
});
