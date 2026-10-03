import { defineConfig } from '@playwright/test';

export default defineConfig({
	testDir: './browser-tests',
	projects: [{ name: 'chromium' }, { name: 'chromium-hidpi', use: { deviceScaleFactor: 2 } }],
	fullyParallel: true,
	forbidOnly: Boolean(process.env.CI),
	retries: process.env.CI ? 1 : 0,
	use: {
		baseURL: 'http://127.0.0.1:4173',
		viewport: { width: 1280, height: 800 },
		trace: 'retain-on-failure'
	},
	webServer: {
		command: 'npm run preview -- --host 127.0.0.1 --port 4173 --strictPort',
		url: 'http://127.0.0.1:4173',
		reuseExistingServer: false
	}
});
