// Real transport test: responsive subscribers share work while TCP peers stop reading.
import assert from 'node:assert/strict';
import net from 'node:net';
import {randomBytes, createHash} from 'node:crypto';
import {readFile, readlink, mkdir, writeFile} from 'node:fs/promises';
const output=process.argv[2] ?? 'artifacts/feature-publisher-v2/load.json';
const pid=Number(process.argv[3]);
const api=process.env.FEATURE_LOAD_API ?? 'http://127.0.0.1:3000';
const wsUrl=process.env.FEATURE_LOAD_WS ?? 'ws://127.0.0.1:3001/ws?symbol=BTCUSDT';
const metricsUrl=process.env.FEATURE_LOAD_METRICS ?? 'http://127.0.0.1:9090/metrics';
const frozenFixture=process.env.FEATURE_LOAD_FROZEN === '1';
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const get=async path=>{const response=await fetch(api+path,{signal:AbortSignal.timeout(10000)});assert.ok(response.ok);return response.json();};
const metrics=async()=>{const r=await fetch(metricsUrl);const text=await r.text();return Number(text.match(/^websocket_send_timeouts_total\{[^\n]+\} ([\d.]+)$/m)?.[1]??0);};
const rss=async()=>pid?Number((await readFile(`/proc/${pid}/status`,'utf8')).match(/^VmRSS:\s+(\d+)/m)[1])*1024:0;
function masked(text) {const payload=Buffer.from(text),mask=randomBytes(4);assert.ok(payload.length<126);return Buffer.concat([Buffer.from([0x81,0x80|payload.length]),mask,Buffer.from(payload.map((b,i)=>b^mask[i%4]))]);}
function slowClient() {return new Promise((resolve,reject)=>{
 const target=new URL(wsUrl);const socket=net.connect(Number(target.port),target.hostname);let header='';socket.on('error',reject);
 socket.on('connect',()=>socket.write(`GET ${target.pathname+target.search} HTTP/1.1\r\nHost: ${target.host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${randomBytes(16).toString('base64')}\r\nSec-WebSocket-Version: 13\r\n\r\n`));
 socket.on('data',chunk=>{header+=chunk.toString('latin1');if(!header.includes('\r\n\r\n'))return;assert.ok(header.startsWith('HTTP/1.1 101'));socket.removeAllListeners('data');socket.pause();socket.write(masked(JSON.stringify({type:'subscribe_features',timeframe:'1m',subscription_id:1})));resolve(socket);});
});}
const sockets=[],clients=[],errors=[],slow=[],samples=[];
const binary=pid?await readlink(`/proc/${pid}/exe`):null;
const backendSha=pid?createHash('sha256').update(await readFile(`/proc/${pid}/exe`)).digest('hex'):null;
const before=await get('/api/collection'),timeoutsBefore=await metrics(),rssBefore=await rss();
try {
 for(const timeframe of ['1m','1m','5m','15m']) {
  const client={timeframe,frames:0,snapshots:0,deltas:0,max_bytes:0,max_age_ms:0,revision:null,epoch:null};clients.push(client);
  const ws=new WebSocket(wsUrl);sockets.push(ws);
  ws.onerror=()=>errors.push('responsive socket error');
  ws.onmessage=event=>{try {const frame=JSON.parse(String(event.data));if(frame.type==='protocol')ws.send(JSON.stringify({type:'subscribe_features',timeframe,subscription_id:1}));if(!['feature_snapshot','feature_delta'].includes(frame.type))return;
   if(frame.type==='feature_delta'){assert.equal(frame.base_revision,client.revision);assert.equal(frame.publisher_epoch,client.epoch);client.deltas++;}else client.snapshots++;
   client.revision=frame.revision;client.epoch=frame.publisher_epoch;client.frames++;client.max_bytes=Math.max(client.max_bytes,Buffer.byteLength(String(event.data)));client.max_age_ms=Math.max(client.max_age_ms,Date.now()-frame.published_at_ms);
  }catch(error){errors.push(error.message);}};
 }
 slow.push(...await Promise.all([slowClient(),slowClient()]));
 const began=Date.now();let lastProgress=began,lastSequence=before.revisions_committed,maxStall=0;
 while(Date.now()-began<30000){await sleep(1000);const status=await get('/api/collection');const now=Date.now();if(status.revisions_committed!==lastSequence){lastSequence=status.revisions_committed;lastProgress=now;}maxStall=Math.max(maxStall,now-lastProgress);samples.push({elapsed_ms:now-began,rss_bytes:await rss(),revision:status.revisions_committed});}
 const after=await get('/api/collection'),timeoutsAfter=await metrics(),peakRss=Math.max(rssBefore,...samples.map(s=>s.rss_bytes));
 const report={passed:false,backend_binary:binary,backend_sha256:backendSha,frozen_fixture:frozenFixture,responsive_clients:4,non_reading_tcp_clients:2,duration_seconds:30,clients,send_timeouts:timeoutsAfter-timeoutsBefore,max_minute_stall_ms:maxStall,backend_rss_before:rssBefore,backend_rss_peak:peakRss,backend_rss_growth:peakRss-rssBefore,samples,feature_artifact_sha256:before.feature_artifact_sha256};
 await mkdir(new URL('../artifacts/feature-publisher-v2/',import.meta.url),{recursive:true});await writeFile(output,JSON.stringify(report,null,2)+'\n');
 assert.deepEqual(errors,[]);assert.ok(clients.every(c=>c.frames>=10&&c.snapshots>=1&&c.deltas>=1));assert.ok(clients.every(c=>c.max_bytes<8*1024*1024&&c.max_age_ms<5000));
 assert.ok(timeoutsAfter-timeoutsBefore>=2,'non-reading TCP peers must hit the send deadline');if(!frozenFixture){assert.ok(after.events_committed>before.events_committed&&after.revisions_committed>before.revisions_committed);assert.ok(maxStall<=10000);}assert.ok(peakRss-rssBefore<384*1024*1024,'bounded backend RSS growth under this load');

 report.passed=true;await writeFile(output,JSON.stringify(report,null,2)+'\n');console.log(JSON.stringify({...report,samples:undefined}));
} finally {for(const ws of sockets)ws.close();for(const socket of slow)socket.destroy();}
