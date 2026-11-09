#!/usr/bin/env python3
"""Deploy a prepared local release, stopping only the explicitly identified collector."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import signal
import shutil
import subprocess
import time
import urllib.request

parser = argparse.ArgumentParser()
parser.add_argument('--release', type=Path, required=True)
parser.add_argument('--previous-pid', type=int, required=True)
parser.add_argument('--report', type=Path, default=Path('artifacts/acceptance/deployment.json'))
parser.add_argument('--journal-backup', type=Path, help='Create a stopped-writer research backup before starting the new journal schema')
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
release = args.release.resolve()
if not release.is_relative_to(root / 'logs/releases'):
    raise SystemExit('Release must be prepared under logs/releases')
old = Path(f'/proc/{args.previous_pid}/exe').resolve(strict=True)
if not old.is_relative_to(root / 'logs/releases') or old.name != 'backend':
    raise SystemExit('Refusing to stop a process that is not a prepared collector release')
if not (release/'backend').is_file() or not (release/'frontend/index.html').is_file():
    raise SystemExit('Backend and frontend must both be prepared before deployment')
if args.journal_backup and args.journal_backup.resolve().exists():
    raise SystemExit('Backup destination already exists; refusing to stop the current collector')
os.kill(args.previous_pid, signal.SIGTERM)
deadline = time.monotonic()+45
while Path(f'/proc/{args.previous_pid}/exe').exists():
    if time.monotonic() >= deadline:
        raise SystemExit('Old collector did not stop cleanly; refusing forced termination')
    time.sleep(0.1)
if args.journal_backup:
    backup = args.journal_backup.resolve()
    if backup.exists(): raise SystemExit('Backup destination already exists; refusing overwrite')
    shutil.copytree(root/'trade_data/research', backup/'research')
    (backup/'release.json').write_text(json.dumps({'previous_release':str(old.parent),'journal_schema':1,'stopped_at_ms':int(time.time()*1000)}))
env = dict(os.environ, CONFIG_PATH=str(root/'backend/config.toml'), TRADING_DATA_DIR=str(root/'trade_data'), TRADING_FRONTEND_DIR=str(release/'frontend'))
with (release/'runtime.log').open('a') as log:
    process = subprocess.Popen([str(release/'backend'), '--collect', 'BTCUSDT'], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
status = None
deadline = time.monotonic()+60
while time.monotonic() < deadline:
    if process.poll() is not None:
        raise SystemExit(f'Release exited {process.returncode}; inspect {release}/runtime.log')
    try:
        with opener.open('http://127.0.0.1:3000/api/collection', timeout=5) as response:
            status=json.load(response)
        if status.get('mode')=='service' and status.get('subscriptions')==['BTCUSDT']:
            with opener.open('http://127.0.0.1:3000/api/markets/BTCUSDT/research/features?timeframe=5m&require_eligible=false', timeout=6) as response:
                feature = json.load(response)
            if feature.get('decision', {}).get('features') is not None:
                break
    except Exception:
        pass
    time.sleep(0.2)
else:
    raise SystemExit(f'Release is running as PID {process.pid} but readiness timed out')
report={'pid':process.pid,'previous_pid':args.previous_pid,'release':str(release), 'backend_sha256':hashlib.sha256((release/'backend').read_bytes()).hexdigest(),'collection':status,'dashboard':'http://127.0.0.1:3000/'}
args.report.parent.mkdir(parents=True, exist_ok=True)
args.report.write_text(json.dumps(report,indent=2)+'\n')
print(json.dumps(report))
