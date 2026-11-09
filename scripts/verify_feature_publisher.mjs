import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { chromium } from '../frontend/node_modules/@playwright/test/index.mjs';
import { decisionFromSnapshot, decisionVector, FEATURE_FILES } from '../packages/market-features/index.js';
const base='http://127.0.0.1:3000';
const json=async(path)=>{ const r=await fetch(base+path); assert.ok(r.ok,`${path}: ${r.status}`);return r.json(); };
// Prove the default view is available before opening any chart in this check.
const publication=await json('/api/markets/BTCUSDT/research/features?timeframe=5m&require_eligible=false');
const artifact=createHash('sha256').update(Buffer.concat(await Promise.all(FEATURE_FILES.map(name=>readFile(new URL('../packages/market-features/'+name,import.meta.url)))))).digest('hex');
assert.equal(publication.feature_artifact_sha256,artifact);
assert.ok(publication.decision.features);
assert.ok(publication.durable_available_at_ms<=publication.input_cutoff_ms);
assert.ok(publication.input_cutoff_ms<=publication.feature_ready_at_ms);
assert.ok(publication.feature_ready_at_ms<=publication.published_at_ms);
assert.ok(publication.published_at_ms<=publication.served_at_ms);
assert.equal(publication.decision_time_ms,null);
const gatedResponse=await fetch(base+'/api/markets/BTCUSDT/research/features?timeframe=5m');
const gated=await gatedResponse.json();
assert.equal(gatedResponse.status,gated.eligibility.eligible_for_decision?200:503);

const parameters=new URLSearchParams({at_ms:publication.input_cutoff_ms,through_sequence:publication.through_sequence,from_ms:publication.input_from_ms,to_ms:publication.input_cutoff_ms+1});
const snapshot=await json('/api/markets/BTCUSDT/research/as-of?'+parameters);
assert.deepEqual(JSON.parse(JSON.stringify(decisionVector(decisionFromSnapshot(snapshot,'5m')))),publication.decision);
const errors=[],publications=[],statuses=[];
const browser=await chromium.launch({headless:true});
try {
    const page=await browser.newPage({viewport:{width:1280,height:800}});
    page.on('pageerror',e=>errors.push(e.message));
    page.on('console',m=>{if(m.type()==='error') errors.push(m.text());});
    page.on('websocket',socket=>socket.on('framereceived',({payload})=>{
        const frame=JSON.parse(String(payload));
        if(frame.type==='feature_status') statuses.push(frame.status);
        if(['feature_snapshot','feature_delta'].includes(frame.type)) publications.push({type:frame.type,timeframe:frame.timeframe,subscription_id:frame.subscription_id,revision:frame.revision,base_revision:frame.base_revision,bars:frame.bars.length,bytes:Buffer.byteLength(payload)});
    }));
    await page.goto(base,{waitUntil:'domcontentloaded'});
    await page.getByText('Loading market data…').waitFor({state:'hidden',timeout:30000});
    for(const [previous,timeframe] of [['5m','1m'],['1m','15m'],['15m','5m']]) {
        await page.getByRole('button',{name:previous,exact:true}).click();
        await page.getByRole('button',{name:timeframe,exact:true}).click();
        const deadline=Date.now()+15000;
        const index=publications.length;
        while(!publications.slice(index).some(p=>p.timeframe===timeframe)) {
            assert.ok(Date.now()<deadline,`missing ${timeframe} publication`);
            await new Promise(resolve=>setTimeout(resolve,100));
        }
    }
    const deadline=Date.now()+10000;
    while(!publications.some(p=>p.type==='feature_delta')) {
        assert.ok(Date.now()<deadline,'no incremental publication');
        await new Promise(resolve=>setTimeout(resolve,100));
    }
    assert.deepEqual(errors,[]);
    assert.ok(publications.filter(p=>p.timeframe==='1m').every(p=>p.bytes<8*1024*1024));
    assert.ok(publications.some(p=>p.timeframe==='1m'&&p.bars>19000));
    const report={passed:true,eligibility_checked:true,default_api_status:gatedResponse.status,eligibility:gated.eligibility,headless_before_browser:true,replay_matches_live_decision:true,feature_artifact_sha256:artifact,
        source_sequence:publication.through_sequence,source_journal_hash:publication.journal_hash,input_from_ms:publication.input_from_ms,
        node_version:process.version,publications,statuses,javascript_errors:errors};
    await mkdir('artifacts/feature-publisher-v2',{recursive:true});
    await writeFile('artifacts/feature-publisher-v2/live-verification.json',JSON.stringify(report,null,2)+'\n');
    console.log(JSON.stringify(report));
} finally { await browser.close(); }
