#!/usr/bin/env python3
"""Crash only a feature worker in an isolated restored service; never touch live data."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import time
import urllib.request

parser=argparse.ArgumentParser()
parser.add_argument('--binary',type=Path,required=True)
parser.add_argument('--backup',type=Path,required=True)
parser.add_argument('--output',type=Path,required=True)
args=parser.parse_args()
root=Path(__file__).resolve().parents[1]
output=args.output.resolve()
output.mkdir(parents=True,exist_ok=True)
data=output/'restored'
if data.exists(): raise SystemExit('Use a new output directory; existing data will not be overwritten')
shutil.copytree(args.backup/'research',data/'research')
def port():
    with socket.socket() as listener:
        listener.bind(('127.0.0.1',0)); return listener.getsockname()[1]
ports=set()
while len(ports)<3: ports.add(port())
api,ws,metrics=ports
config=(root/'backend/config.toml').read_text().replace('port = 3000',f'port = {api}').replace('ws_port = 3001',f'ws_port = {ws}').replace('metrics_port = 9090',f'metrics_port = {metrics}').replace('enable_indicator_backfill = true','enable_indicator_backfill = false').replace('enable_daily_reconciliation = true','enable_daily_reconciliation = false')
# This fixture replays a backup only; exchange connections are deliberately unavailable.
config=re.sub(r'"(https?|wss?)://[^/"\n]+',lambda m:'"'+('ws' if m.group(1).startswith('ws') else 'http')+'://127.0.0.1:1',config)
config_path=output/'config.toml';config_path.write_text(config)
env=dict(os.environ,CONFIG_PATH=str(config_path),TRADING_DATA_DIR=str(data),TRADING_FRONTEND_DIR='')
opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
def get(path):
    with opener.open(f'http://127.0.0.1:{api}'+path,timeout=6) as response: return json.load(response)
def workers(parent):
    children=set()
    for path in Path(f'/proc/{parent}/task').glob('*/children'):
        try: children.update(int(n) for n in path.read_text().split())
        except FileNotFoundError: pass
    found=[]
    for child in children:
        try:
            command=Path(f'/proc/{child}/cmdline').read_bytes().split(b'\0')
            if any(str(data/'research/feature-runtime').encode() in part and part.endswith(b'/worker.mjs') for part in command): found.append(child)
        except FileNotFoundError: pass
    return found
with (output/'runtime.log').open('w') as log:
    process=subprocess.Popen([str(args.binary.resolve()),'--collect','BTCUSDT'],env=env,cwd=root,stdout=log,stderr=subprocess.STDOUT)
try:
    deadline=time.monotonic()+60
    before=None
    while time.monotonic()<deadline:
        assert process.poll() is None,'isolated backend exited during startup'
        try:
            before=get('/api/markets/BTCUSDT/research/features?timeframe=5m&require_eligible=false')
            if before['decision']['features'] and len(workers(process.pid))==1: break
        except Exception: pass
        time.sleep(.1)
    else: raise AssertionError('isolated publisher did not become ready')
    original=workers(process.pid)[0]
    watermark=get('/api/collection')
    began=time.monotonic()
    os.kill(original,signal.SIGKILL)
    after=None
    while time.monotonic()-began<20:
        assert process.poll() is None,'worker failure stopped the backend'
        try:
            after=get('/api/markets/BTCUSDT/research/features?timeframe=5m&require_eligible=false')
            replacement=workers(process.pid)
            if len(replacement)==1 and replacement[0]!=original and after['input_cutoff_ms']>before['input_cutoff_ms']: break
        except Exception: pass
        time.sleep(.1)
    else: raise AssertionError('feature worker did not recover')
    assert before['decision']['features']==after['decision']['features'],'reseed changed restored closed features'
    assert before['decision']['sequential_vwap']==after['decision']['sequential_vwap'],'reseed changed restored anchors'
    current=get('/api/collection')
    assert current['revisions_committed']>=watermark['revisions_committed']
    assert current['events_committed']>=watermark['events_committed']
    report={'passed':True,'isolated_backup':str(args.backup),'feature_worker_sigkill':True,'backend_survived':True,
        'headless_worker_restarted':True,'reseeded_features_identical':True,'recovery_seconds':round(time.monotonic()-began,3),
        'feature_artifact_sha256':after['feature_artifact_sha256'],'revision_watermark':after['through_sequence']}
    (output/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report))
finally:
    process.terminate()
    try: process.wait(timeout=45)
    except subprocess.TimeoutExpired: process.kill();process.wait()
