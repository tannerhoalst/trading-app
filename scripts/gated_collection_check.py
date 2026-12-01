"""Wait for a verified aggregate BTC label, then audit one uninterrupted collection day."""
import argparse
import fcntl
import json
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

from collection_soak import BackendIdentity, atomic_json

ROOT = Path(__file__).resolve().parents[1]
CLI = ROOT / 'packages/trading-lab/cli.mjs'
UNIT = 'bitcoin-market-observatory.service'
DAY = 86400
AGGREGATE_PROFILES = ('aggregate', 'aggregate_relative', 'aggregate_relative_v2', 'aggregate_relative_book')


def observe(directory, artifact, seconds):
    return subprocess.Popen(['node', CLI, 'shadow', '--output', directory,
                             '--artifact', artifact, '--seconds', str(seconds)], cwd=ROOT)


def audited(directory, window=()):
    cli = directory / 'artifact/trading-lab/cli.mjs'
    def report(command, *args):
        return json.loads(subprocess.check_output(['node', cli, command, '--run', directory, *args]))
    verification = report('verify')
    if verification.get('passed') is not True:
        raise RuntimeError('Shadow replay verification failed')
    coverage = report('coverage', *window)
    if coverage['profile'] not in AGGREGATE_PROFILES or not coverage['end_clock_recorded']:
        raise RuntimeError('Incomplete aggregate observation')
    atomic_json(directory.parent / 'verification.json', verification)
    atomic_json(directory.parent / 'coverage.json', coverage)
    return coverage


def collector_identity():
    pid = subprocess.check_output(['systemctl', '--user', 'show', UNIT,
                                   '--property=MainPID', '--value'], text=True)
    return BackendIdentity(int(pid))


def wait_for_label(root, artifact):
    api = 'http://127.0.0.1:3000/api/markets/BTCUSDT/research/features?timeframe=5m&require_eligible=false'
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    while True:
        try:
            with client.open(api, timeout=10) as response:
                publication = json.load(response)
            eligibility = publication['eligibility']
            feature = ((publication.get('decision') or {}).get('features') or {})
            windows = {name: {key: (feature.get(field) or {}).get(key)
                              for key in ('sampleCount', 'partial')}
                       for name, field in [('bands', 'rollingBands'), ('cvd', 'rollingCvd')]}
            summary = {'windows': windows, 'oi_samples': feature.get('openInterestSampleCount'),
                       'observed_at_ms': time.time_ns() // 1000000,
                       'input_cutoff_ms': publication['input_cutoff_ms'],
                       'eligible': eligibility['eligible_for_decision'],
                       'reasons': eligibility['reasons']}
        except (OSError, ValueError, KeyError) as error:
            summary = {'observed_at_ms': time.time_ns() // 1000000, 'error': str(error)}
        atomic_json(root / 'status.json', {'phase': 'waiting_for_eligible_publication', **summary})
        if summary.get('eligible') is not True:
            time.sleep(60)
            continue
        identity = collector_identity()
        attempt = Path(tempfile.mkdtemp(prefix='probe-', dir=root))
        shadow = attempt / 'shadow'
        atomic_json(root / 'status.json', {'phase': 'awaiting_matched_label', 'attempt': str(attempt)})
        if observe(shadow, artifact, 900).wait() != 0:
            raise RuntimeError('Shadow probe interrupted')
        coverage = audited(shadow)
        identity.check()
        label = coverage['first_matched_label']
        if label and all(label[k]['liquidity'] == 'observed_best_bid_ask' for k in ('entry', 'exit')):
            atomic_json(attempt / 'matched-label.json', {'label': label, 'backend': identity.evidence})
            return identity, attempt


def run(root, artifact):
    if (root / 'result.json').is_file():
        return
    identity, probe = wait_for_label(root, artifact)
    attempt = Path(tempfile.mkdtemp(prefix='day-', dir=root))
    shadow = attempt / 'shadow'
    # Start observing before the soak. Keep the book running past its end so the
    # last decision in the measured window gets its full five-minute horizon.
    observer = observe(shadow, artifact, DAY + 420)
    process = None
    try:
        for _ in range(60):
            audit = shadow / 'audit.jsonl'
            if audit.exists() and audit.stat().st_size:
                break
            if observer.poll() is not None:
                raise RuntimeError('Shadow startup failed')
            time.sleep(1)
        else:
            raise RuntimeError('Shadow startup timed out')
        identity.check()
        atomic_json(root / 'status.json', {'phase': '24h_check', 'probe': str(probe), 'attempt': str(attempt)})
        soak = attempt / 'soak'
        process = subprocess.Popen([sys.executable, ROOT / 'scripts/collection_soak.py', '--require-eligible',
                                    '--seconds', str(DAY), '--backend-pid', str(identity.pid), '--output', soak])
        while process.poll() is None:
            if observer.poll() is not None:
                raise RuntimeError('Shadow ended before collection check')
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                continue
        report = json.loads((soak / 'report.json').read_text())
        if process.returncode not in (0, 1) or not report['duration_completed']:
            raise RuntimeError('Collection check interrupted')
        if observer.wait() != 0:
            raise RuntimeError('Day shadow interrupted')
    finally:
        for child in (process, observer):
            if child is not None and child.poll() is None:
                child.terminate()
                child.wait()
    start = round(json.loads((soak / 'run.json').read_text())['started']['wall'] * 1000)
    coverage = audited(shadow, ('--from', str(start), '--to', str(start + DAY * 1000)))
    hours = coverage['utc_hourly_coverage']
    summary = {'phase': 'completed', 'probe': str(probe), 'attempt': str(attempt),
               'health_passed': report['passed'], 'health_failures': report['failure_counts'],
               'scheduled': sum(h['scheduled'] for h in hours),
               'matched_labels': sum(h['labeled_rows'] for h in hours),
               'utc_hourly_coverage': hours}
    atomic_json(root / 'result.json', summary)
    atomic_json(root / 'status.json', summary)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--artifact', type=Path, required=True)
    args = parser.parse_args()
    root = args.output.resolve()
    artifact = args.artifact.resolve()
    if json.loads(artifact.read_text()).get('profile') not in AGGREGATE_PROFILES:
        parser.error('Pass an aggregate shadow model artifact')
    root.mkdir(exist_ok=True, parents=True)
    with (root / 'monitor.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        run(root, artifact)
