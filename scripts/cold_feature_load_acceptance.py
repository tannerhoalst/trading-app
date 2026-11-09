#!/usr/bin/env python3
"""Exercise cold chart caches in an isolated restored collector with exchanges offline."""
import argparse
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
parser=argparse.ArgumentParser()
parser.add_argument('--release',default='server-features-v2.1')
parser.add_argument('--name',default='cold-feature-load-v2')
args=parser.parse_args()
output = root/'logs/acceptance'/args.name
output.mkdir(parents=True, exist_ok=False)
backup = root/'logs/acceptance/pre-schema2-backup/research'
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
def port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0)); return sock.getsockname()[1]
def rss(pid):
    return int(re.search(r'^VmRSS:\s+(\d+)',Path(f'/proc/{pid}/status').read_text(),re.M)[1])*1024
results=[]
for name in [args.release]:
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
        load_env=dict(os.environ, FEATURE_LOAD_API=f'http://127.0.0.1:{api}',FEATURE_LOAD_WS=f'ws://127.0.0.1:{ws}/ws?symbol=BTCUSDT',FEATURE_LOAD_METRICS=f'http://127.0.0.1:{metrics}/metrics',FEATURE_LOAD_FROZEN='1')
        subprocess.run(['node',str(root/'scripts/feature_load_acceptance.mjs'),str(root/'artifacts/feature-publisher-v2/cold-load.json'),str(process.pid)],cwd=root,env=load_env,check=True)
    finally:
        process.terminate()
        try:process.wait(timeout=45)
        except subprocess.TimeoutExpired:process.kill();process.wait()
