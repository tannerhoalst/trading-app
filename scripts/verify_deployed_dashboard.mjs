import { chromium } from '../frontend/node_modules/@playwright/test/index.mjs';
import { mkdir, writeFile } from 'node:fs/promises';
const errors = [];
const browser = await chromium.launch({ headless: true });
try {
    const page = await browser.newPage({viewport:{width:1280,height:800}});
    page.on('pageerror', error => errors.push(error.message));
    await page.goto('http://127.0.0.1:3000/', {waitUntil:'domcontentloaded'});
    await page.getByRole('button', {name:'Bitcoin market', exact:true}).waitFor();
    await page.getByText('Loading market data…').waitFor({state:'hidden',timeout:30000});
    await page.locator('canvas').first().waitFor({state:'visible'});
    const canvases = await page.locator('canvas').evaluateAll(nodes => nodes.map(n=>({width:n.width,height:n.height})));
    if (errors.length || !canvases.length || canvases.some(c=>!c.width||!c.height)) throw new Error(JSON.stringify({errors,canvases}));
    await mkdir('artifacts/acceptance',{recursive:true});
    const result = {passed:true,url:page.url(),javascript_errors:errors,canvases};
    await writeFile('artifacts/acceptance/dashboard.json',JSON.stringify(result,null,2)+'\n');
    console.log(JSON.stringify(result));
} finally { await browser.close(); }
