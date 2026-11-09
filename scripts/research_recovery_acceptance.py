#!/usr/bin/env python3
"""Exercise a full backend crash and restore on a quiescent journal backup, never live data."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import time
import urllib.request

parser = argparse.ArgumentParser()
parser.add_argument('--binary', type=Path, required=True)
parser.add_argument('--backup', type=Path, required=True)
parser.add_argument('--output', type=Path, required=True)
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
output = args.output.resolve()
output.mkdir(parents=True, exist_ok=True)
restored = output / 'restored'
if restored.exists():
    raise SystemExit('Use a new acceptance output directory; existing data will not be overwritten')
shutil.copytree(args.backup / 'research', restored / 'research')

def port():
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        return listener.getsockname()[1]
api, ws, metrics = port(), port(), port()
config = (root / 'backend/config.toml').read_text().replace('port = 3000', f'port = {api}').replace('ws_port = 3001', f'ws_port = {ws}').replace('metrics_port = 9090', f'metrics_port = {metrics}').replace('enable_indicator_backfill = true', 'enable_indicator_backfill = false').replace('enable_daily_reconciliation = true', 'enable_daily_reconciliation = false')
config_path = output / 'config.toml'
config_path.write_text(config)
env = dict(os.environ, CONFIG_PATH=str(config_path), TRADING_DATA_DIR=str(restored), TRADING_FRONTEND_DIR='')
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
base = f'http://127.0.0.1:{api}'
def get(path):
    with opener.open(base+path, timeout=20) as response:
        return response.read()
def launch(log_name):
    log = (output / log_name).open('w')
    process = subprocess.Popen([str(args.binary.resolve()), '--collect', 'BTCUSDT'], env=env, cwd=root, stdout=log, stderr=subprocess.STDOUT)
    log.close()
    deadline = time.monotonic()+60
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f'Backend exited: {process.returncode}; see {log_name}')
        try:
            status = json.loads(get('/api/collection'))
            if status.get('revisions_committed', 0) > 0:
                return process, status
        except Exception:
            pass
        time.sleep(0.1)
    process.kill()
    process.wait()
    raise RuntimeError('Backend startup timed out')

process = None
try:
    process, status = launch('before-crash.log')
    at = int(time.time()*1000)
    start, end = at-86_400_000, at+60_000
    query = f'/api/research/as-of?at_ms={at}&from_ms={start}&to_ms={end}&through_sequence={status["revisions_committed"]}'
    before = get(query)
    snapshot = json.loads(before)
    assert snapshot['rows'], 'restored journal has no recent rows'
    sequence = snapshot['through_sequence']
    raw_sequence = status['events_committed']
    process.kill()  # SIGKILL on Unix; deliberate isolated full-process crash.
    process.wait(timeout=10)
    process = None
    process, after_status = launch('after-crash.log')
    after = get(query)
    assert before == after, 'pinned decision inputs changed after crash'
    assert after_status['revisions_committed'] >= sequence, 'acknowledged minute revision lost'
    assert after_status['events_committed'] >= raw_sequence, 'acknowledged raw inputs lost'
    process.terminate()
    process.wait(timeout=45)
    assert process.returncode == 0, 'restored backend did not shut down cleanly'
    process = None
    exported = subprocess.check_output([str(args.binary.resolve()), 'dataset', str(restored), 'BTCUSDT', str(at), str(start), str(end), str(output/'datasets'), str(sequence)], text=True).strip()
    dataset = Path(exported)
    assert (dataset/'snapshot.json').read_bytes() == before, 'export differs from pinned API dataset'
    command = ['node', str(dataset/'features/cli.mjs'), 'snapshot', str(dataset), str(output/'features'), '5m']
    first = json.loads(subprocess.check_output(command, text=True))
    second = json.loads(subprocess.check_output(command, text=True))
    assert first['decision_id'] == second['decision_id'], 'feature replay is not deterministic'
    report = {'passed': True, 'full_process_sigkill': True, 'journal_backup_restored': True,
              'acknowledged_raw_watermark': raw_sequence, 'acknowledged_revision_watermark': sequence,
              'raw_watermark_after_restart': after_status['events_committed'], 'revision_watermark_after_restart': after_status['revisions_committed'],
              'pinned_snapshot_sha256': hashlib.sha256(before).hexdigest(), 'rows': len(snapshot['rows']),
              'feature_decision_sha256': first['decision_id'], 'dataset': exported}
    (output/'report.json').write_text(json.dumps(report, indent=2)+'\n')
    print(json.dumps(report))
finally:
    if process is not None and process.poll() is None:
        process.terminate()
        try: process.wait(timeout=45)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
