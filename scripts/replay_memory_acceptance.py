#!/usr/bin/env python3
"""Compare migration-prefix replay memory on isolated, identical restored journals."""
import concurrent.futures
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import time
import urllib.request

root = Path(__file__).resolve().parents[1]
output = root/'logs/acceptance/replay-memory-v2'
output.mkdir(parents=True, exist_ok=False)
backup = root/'logs/acceptance/pre-schema2-backup/research'
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
def port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0)); return sock.getsockname()[1]
def rss(pid):
    return int(re.search(r'^VmRSS:\s+(\d+)',Path(f'/proc/{pid}/status').read_text(),re.M)[1])*1024
results=[]
for name in ['server-features-v2','server-features-v2.1']:
    directory=output/name;directory.mkdir();shutil.copytree(backup,directory/'data/research')
    ports=set()
    while len(ports)<3: ports.add(port())
    api,ws,metrics=ports
    config=(root/'backend/config.toml').read_text().replace('port = 3000',f'port = {api}').replace('ws_port = 3001',f'ws_port = {ws}').replace('metrics_port = 9090',f'metrics_port = {metrics}').replace('enable_indicator_backfill = true','enable_indicator_backfill = false').replace('enable_daily_reconciliation = true','enable_daily_reconciliation = false')
    config=re.sub(r'"(https?|wss?)://[^/"\n]+',lambda m:'"'+('ws' if m.group(1).startswith('ws') else 'http')+'://127.0.0.1:1',config)
    (directory/'config.toml').write_text(config)
    env=dict(os.environ,CONFIG_PATH=str(directory/'config.toml'),TRADING_DATA_DIR=str(directory/'data'),TRADING_FRONTEND_DIR='')
    def get(path):
        with opener.open(f'http://127.0.0.1:{api}'+path,timeout=30) as response:return json.load(response)
    with (directory/'runtime.log').open('w') as log:
        process=subprocess.Popen([str(root/'logs/releases'/name/'backend'),'--collect','BTCUSDT'],cwd=root,env=env,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT)
    try:
        deadline=time.monotonic()+60
        while time.monotonic()<deadline:
            assert process.poll() is None
            try:
                publication=get('/api/markets/BTCUSDT/research/features?require_eligible=false')
                if publication['decision']['features']: break
            except Exception: pass
            time.sleep(.1)
        else: raise AssertionError('isolated publisher did not initialize')
        before=rss(process.pid);peak=before;began=time.monotonic()
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            future=pool.submit(get,f'/api/markets/BTCUSDT/research/as-of?at_ms={publication["input_cutoff_ms"]}&from_ms={publication["input_from_ms"]}&to_ms={publication["input_cutoff_ms"]+1}&through_sequence={publication["through_sequence"]}')
            while not future.done():peak=max(peak,rss(process.pid));time.sleep(.01)
            snapshot=future.result();peak=max(peak,rss(process.pid))
        results.append({'release':name,'rows':len(snapshot['rows']),'rss_before':before,'rss_peak':peak,'rss_growth':peak-before,'elapsed_seconds':round(time.monotonic()-began,3),'feature_artifact_sha256':publication['feature_artifact_sha256']})
    finally:
        process.terminate()
        try:process.wait(timeout=45)
        except subprocess.TimeoutExpired:process.kill();process.wait()
report={'passed':results[1]['rss_growth']<results[0]['rss_growth'] and results[1]['rows']==results[0]['rows'],'method':'Separate cold processes; identical pre-migration backup; exchange connections disabled; first as-of query; 10ms RSS samples.','results':results}
(root/'artifacts/feature-publisher-v2/replay-memory.json').write_text(json.dumps(report,indent=2)+'\n')
print(json.dumps(report));raise SystemExit(0 if report['passed'] else 1)
