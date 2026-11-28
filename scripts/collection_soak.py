#!/usr/bin/env python3
"""Measure uninterrupted BTC collection; decision readiness is an additional gate."""
import argparse
import datetime
import hashlib
import json
import math
import os
from pathlib import Path
import signal
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]


def finite(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def clocks():
    # CLOCK_BOOTTIME includes Linux suspend; monotonic alone does not.
    uptime = time.clock_gettime(time.CLOCK_BOOTTIME) if hasattr(time, 'CLOCK_BOOTTIME') else time.monotonic()
    return {'wall': time.time(), 'monotonic': time.monotonic(), 'uptime': uptime}


def atomic_json(path, value):
    temporary = path.with_suffix('.tmp')
    with temporary.open('w') as file:
        json.dump(value, file, indent=2, allow_nan=False)
        file.write('\n')
        file.flush()
        os.fsync(file.fileno())
    temporary.replace(path)


class Observation:
    """Pure acceptance checks, with explicit clocks for suspend/discontinuity tests."""
    def __init__(self, criteria, started, features=False, require_eligible=False):
        self.criteria = criteria
        self.started = started
        self.previous = started
        self.features = features
        self.require_eligible = require_eligible
        self.last_revision = None
        self.last_progress = started['uptime']
        self.artifact = None
        self.count = 0
        self.failure_counts = {}
        self.first = self.last = None
        self.latency_samples = 0
        self.eligible_samples = 0
        self.feed_samples = {key: {'accepted': 0, 'rejected': 0, 'max_age_ms': None}
                             for key in criteria['required_feeds']}

    def evaluate(self, sample, clock):
        c = self.criteria
        failures = list(sample.get('failures', []))
        deltas = {key: clock[key] - self.previous[key] for key in clock}
        sample.update(utc=datetime.datetime.fromtimestamp(clock['wall'], datetime.timezone.utc).isoformat(),
                      elapsed_seconds=clock['uptime'] - self.started['uptime'],
                      wall_elapsed_seconds=clock['wall'] - self.started['wall'],
                      monotonic_elapsed_seconds=clock['monotonic'] - self.started['monotonic'],
                      sampling_gaps_seconds=deltas)
        if any(delta < 0 for delta in deltas.values()):
            failures.append('clock_moved_backwards')
        if max(deltas.values()) > c['sampling_gap_seconds_max']:
            failures.append('sampling_gap_exceeded')
        if max(deltas.values()) - min(deltas.values()) > c['clock_discontinuity_seconds_max']:
            failures.append('clock_discontinuity')
        if sample.get('request_duration_seconds', 0) > c['sampling_gap_seconds_max']:
            failures.append('observation_too_slow')
        self.previous = clock
        status = sample.get('collection', {})
        if status.get('mode') != 'service' or 'BTCUSDT' not in status.get('subscriptions', []):
            failures.append('btc_service_collection_unavailable')
        artifact = status.get('feature_artifact_sha256')
        if not artifact:
            failures.append('feature_artifact_unavailable')
        elif self.artifact is None:
            self.artifact = artifact
        elif artifact != self.artifact:
            failures.append('feature_artifact_changed')
        revision = status.get('revisions_committed')
        if not isinstance(revision, int) or revision <= 0:
            failures.append('durable_revision_unavailable')
        elif self.last_revision is None or revision > self.last_revision:
            self.last_progress = clock['uptime']
            self.last_revision = revision
        elif revision < self.last_revision:
            failures.append('durable_revision_regressed')
        sample['seconds_since_revision_progress'] = clock['uptime'] - self.last_progress
        if sample['seconds_since_revision_progress'] > c['durable_minute_progress_stall_seconds_max']:
            failures.append('durable_minute_progress_stalled')
        latency = sample.get('receipt_to_commit_p99_seconds')
        if not finite(latency) or latency < 0:
            failures.append('durable_latency_unavailable')
        else:
            self.latency_samples += 1
            if latency > c['receipt_to_durable_commit_p99_seconds_max']:
                failures.append('receipt_to_commit_p99_exceeded')
        if self.features:
            failures.extend(self.check_feature(sample, clock['wall'] * 1000))
        sample['failures'] = sorted(set(failures))
        for failure in sample['failures']:
            self.failure_counts[failure] = self.failure_counts.get(failure, 0) + 1
        self.count += 1
        if self.first is None:
            self.first = sample
        self.last = sample
        return sample

    def check_feature(self, sample, now_ms):
        c = self.criteria
        feature = sample.get('feature', {})
        failures = []
        if (feature.get('schema_version') != 2 or feature.get('symbol') != 'BTCUSDT'
                or feature.get('timeframe') != '5m'
                or feature.get('feature_artifact_sha256') != self.artifact):
            failures.append('feature_contract_mismatch')
        published = feature.get('published_at_ms')
        age = now_ms - published if finite(published) else None
        sample['feature_age_ms'] = age
        if age is None or not 0 <= age <= c['feature_publication_age_ms_max']:
            failures.append('feature_publication_stale_or_invalid')
        if not finite(feature.get('through_sequence')) or feature['through_sequence'] <= 0 or not sample.get('decision_available'):
            failures.append('headless_feature_decision_unavailable')
        cutoff = feature.get('input_cutoff_ms')
        elapsed = now_ms - cutoff if finite(cutoff) else None
        if elapsed is None or elapsed < 0:
            failures.append('feature_input_cutoff_invalid')
        eligibility = feature.get('eligibility', {})
        source_age = eligibility.get('source_age_ms')
        actual_age = source_age + elapsed if finite(source_age) and elapsed is not None else None
        sample['source_age_at_observation_ms'] = actual_age
        if (actual_age is None or source_age < 0 or elapsed < 0
                or not 0 <= actual_age <= c['source_age_ms_max']):
            failures.append('market_source_stale_or_invalid')
        feeds = eligibility.get('feeds', [])
        if not isinstance(feeds, list):
            feeds = []
        by_key = {f.get('key'): f for f in feeds if isinstance(f, dict)}
        if len(by_key) != len(feeds):
            failures.append('duplicate_or_invalid_feed_evidence')
        sample['feed_acceptance'] = {}
        for key, stats in self.feed_samples.items():
            feed = by_key.get(key, {})
            age = feed.get('age_ms')
            actual = age + elapsed if finite(age) and elapsed is not None else None
            accepted = (actual is not None and elapsed >= 0 and age >= 0
                        and actual <= c['feed_age_ms_max']
                        and feed.get('connected') is True and feed.get('fresh') is True)
            stats['accepted' if accepted else 'rejected'] += 1
            if actual is not None:
                stats['max_age_ms'] = max(stats['max_age_ms'] or 0, actual)
            sample['feed_acceptance'][key] = {'accepted': accepted, 'age_at_observation_ms': actual}
            if not accepted:
                failures.append(f'feed_unavailable:{key}')
        eligible = eligibility.get('eligible_for_decision') is True
        self.eligible_samples += int(eligible)
        if self.require_eligible and not eligible:
            failures.append('decision_ineligible')
        return failures

    def report(self, requested_seconds, finished=False, interrupted=False):
        elapsed = self.last['elapsed_seconds'] if self.last else 0
        failures = dict(self.failure_counts)
        if interrupted:
            failures['observation_interrupted'] = 1
        duration_complete = finished and not interrupted and elapsed >= requested_seconds
        passed = (duration_complete and not failures and self.latency_samples == self.count
                  and self.count > 1 and elapsed >= self.criteria['smoke_duration_seconds'])
        return {'schema_version': 3, 'criteria': self.criteria,
                'scope': 'decision_eligibility' if self.require_eligible else 'collection_health',
                'status': 'interrupted' if interrupted else 'completed' if finished else 'running',
                'valid_so_far': not failures, 'passed': passed,
                'requested_seconds': requested_seconds, 'elapsed_seconds': elapsed,
                'duration_completed': duration_complete,
                'extended_soak_completed': bool(passed and self.features and
                    elapsed >= self.criteria['extended_soak_duration_seconds']),
                'samples': self.count, 'latency_samples': self.latency_samples,
                'features_checked': self.features,
                'decision_eligible_samples': self.eligible_samples,
                'decision_ready': bool(passed and self.features and self.eligible_samples == self.count),
                'per_feed': self.feed_samples if self.features else {},
                'failures': sorted(failures), 'failure_counts': failures,
                'first': self.first, 'last': self.last}


class BackendIdentity:
    def __init__(self, pid):
        self.pid = pid
        self.executable = Path(f'/proc/{pid}/exe')
        self.binary = self.executable.resolve(strict=True)
        self.fingerprint = self.read_fingerprint()
        self.start = self.read_start()
        self.evidence = {'pid': pid, 'binary': str(self.binary),
                         'sha256': hashlib.sha256(self.executable.read_bytes()).hexdigest(),
                         'process_start_ticks': self.start}

    def read_fingerprint(self):
        stat = self.executable.stat()
        return (stat.st_ino, stat.st_mtime_ns, stat.st_size)

    def read_start(self):
        return Path(f'/proc/{self.pid}/stat').read_text().rpartition(') ')[2].split()[19]

    def check(self):
        if (self.binary != self.executable.resolve(strict=True)
                or self.fingerprint != self.read_fingerprint() or self.start != self.read_start()):
            raise RuntimeError('collector process or release changed')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--api', default='http://127.0.0.1:3000')
    parser.add_argument('--metrics', default='http://127.0.0.1:9090/metrics')
    parser.add_argument('--seconds', type=int, default=600)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--features', action='store_true', default=True, help='Compatibility flag: source, publication and all required feed checks are always enabled')
    parser.add_argument('--require-eligible', action='store_true', help='Additionally require complete coverage and feature warmup in every sample; implies --features')
    parser.add_argument('--backend-pid', type=int, help='Pin the collector process and immutable binary')
    args = parser.parse_args()
    if args.seconds <= 0:
        parser.error('--seconds must be positive')
    args.features |= args.require_eligible
    criteria = json.loads((ROOT / 'artifacts/acceptance/criteria.json').read_text())
    # Each directory is one immutable observation; never append to an older run.
    args.output.mkdir(parents=True, exist_ok=False)
    identity = BackendIdentity(args.backend_pid) if args.backend_pid else None
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def get(url):
        with opener.open(url, timeout=10) as response:
            return response.read().decode()

    def decode(value):
        def reject_constant(value):
            raise ValueError(f'Non-finite JSON value: {value}')
        return json.loads(value, parse_constant=reject_constant)

    interrupted = False

    def stop(_signal, _frame):
        nonlocal interrupted
        interrupted = True

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    started = clocks()
    observation = Observation(criteria, started, args.features, args.require_eligible)
    atomic_json(args.output / 'run.json', {
        'schema_version': 3, 'started': started, 'arguments': {**vars(args), 'output': str(args.output)},
        'criteria': criteria, 'backend_identity': identity.evidence if identity else None,
        'monitor_sha256': hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        'elapsed_clock': 'CLOCK_BOOTTIME' if hasattr(time, 'CLOCK_BOOTTIME') else 'monotonic'})
    while True:
        before = clocks()
        sample = {'failures': []}
        try:
            if identity:
                identity.check()
            sample['collection'] = decode(get(args.api + '/api/collection'))
            metrics = get(args.metrics)
            sample['metrics'] = '\n'.join(line for line in metrics.splitlines() if line.startswith(
                ('research_', 'feature_', 'memory_usage_bytes', 'cpu_usage_percent', 'aggregate_venue_coverage')))
            for line in metrics.splitlines():
                if line.startswith('memory_usage_bytes '):
                    sample['backend_rss_bytes'] = float(line.rsplit(' ', 1)[1])
                if line.startswith('research_receipt_to_commit_seconds{') and 'journal="events"' in line and 'quantile="0.99"' in line:
                    value = float(line.rsplit(' ', 1)[1])
                    sample['receipt_to_commit_p99_seconds'] = value if finite(value) else None
                if line.startswith('research_journal_write_failures_total ') and float(line.rsplit(' ', 1)[1]) > 0:
                    sample['failures'].append('journal_write_failure')
            if args.features:
                feature = decode(get(args.api + '/api/markets/BTCUSDT/research/features?timeframe=5m&require_eligible=false'))
                sample['feature'] = {k: v for k, v in feature.items() if k != 'decision'}
                decision = feature.get('decision', {}).get('features')
                sample['decision_available'] = isinstance(decision, dict)
                sample['decision_coverage'] = {key: decision.get(key) for key in
                    ('time', 'coverage', 'deltaComplete', 'deltaFinalized', 'tradeCoverageMask')} if decision else None
        except Exception as error:
            sample['error'] = str(error)
            sample['failures'].append('observation_unavailable')
        now = clocks()
        sample['request_duration_seconds'] = now['uptime'] - before['uptime']
        observation.evaluate(sample, now)
        with (args.output / 'samples.jsonl').open('a') as file:
            file.write(json.dumps(sample, allow_nan=False) + '\n')
            file.flush()
            os.fsync(file.fileno())
        done = sample['elapsed_seconds'] >= args.seconds or interrupted
        report = observation.report(args.seconds, finished=done, interrupted=interrupted)
        report['backend_identity'] = identity.evidence if identity else None
        atomic_json(args.output / 'report.json', report)
        if done:
            break
        delay = min(criteria['sampling_interval_seconds'], max(0, args.seconds - sample['elapsed_seconds']))
        time.sleep(delay)
    print(json.dumps({k: v for k, v in report.items() if k not in ('first', 'last', 'criteria', 'per_feed')}))
    return 0 if report['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
