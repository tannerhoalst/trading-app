#!/usr/bin/env python3
"""Acceptance-monitor regressions: healthy compute is not fresh market data."""
import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
from io import BytesIO

import gated_collection_check as gate

from collection_soak import Observation

ROOT = Path(__file__).resolve().parents[1]
CRITERIA = json.loads((ROOT / 'artifacts/acceptance/criteria.json').read_text())
START = {'wall': 1800000000, 'monotonic': 100, 'uptime': 100}


def clock(seconds=0, wall_extra=0, uptime_extra=0):
    return {key: value + seconds + (wall_extra if key == 'wall' else uptime_extra if key == 'uptime' else 0)
            for key, value in START.items()}


def sample(seconds=0):
    now = (START['wall'] + seconds) * 1000
    return {'collection': {'mode': 'service', 'subscriptions': ['BTCUSDT'],
                           'feature_artifact_sha256': 'artifact', 'revisions_committed': 100 + seconds},
            'receipt_to_commit_p99_seconds': 0.02, 'decision_available': True,
            'feature': {'schema_version': 2, 'symbol': 'BTCUSDT', 'timeframe': '5m',
                        'feature_artifact_sha256': 'artifact', 'through_sequence': 100 + seconds,
                        'published_at_ms': now - 100, 'input_cutoff_ms': now - 500,
                        'eligibility': {'source_age_ms': 65000, 'eligible_for_decision': True,
                            'feeds': [{'key': key, 'age_ms': 1000, 'connected': True, 'fresh': True}
                                      for key in CRITERIA['required_feeds']]}}}


class SoakTests(unittest.TestCase):
    def observer(self, **kwargs):
        return Observation(copy.deepcopy(CRITERIA), START, features=True, **kwargs)

    def test_normal_uninterrupted_smoke_and_extended_duration(self):
        observer = self.observer()
        for second in range(0, 601, 5):
            self.assertEqual(observer.evaluate(sample(second), clock(second))['failures'], [])
        self.assertFalse(observer.report(600)['passed'], 'running monitor cannot pass')
        report = observer.report(600, finished=True)
        self.assertTrue(report['passed'])
        self.assertTrue(report['decision_ready'])
        self.assertFalse(report['extended_soak_completed'])
        self.assertFalse(observer.report(86400, finished=True)['passed'], 'smoke cannot satisfy requested 24 hours')
        self.assertTrue(all(s['accepted'] == 121 and not s['rejected'] for s in report['per_feed'].values()))

    def test_fourteen_hour_suspend_cannot_count_as_six_seconds_of_continuity(self):
        observer = self.observer()
        observer.evaluate(sample(), clock())
        result = observer.evaluate(sample(6), clock(6, wall_extra=14*3600, uptime_extra=14*3600))
        self.assertIn('sampling_gap_exceeded', result['failures'])
        self.assertIn('clock_discontinuity', result['failures'])
        self.assertFalse(observer.report(600, finished=True)['passed'])

    def test_wall_jump_detected_even_without_boottime(self):
        result = self.observer().evaluate(sample(6), clock(6, wall_extra=14*3600))
        self.assertIn('clock_discontinuity', result['failures'])
        self.assertIn('sampling_gap_exceeded', result['failures'])

    def test_backward_clock_and_small_discontinuity(self):
        for extra in [-10, 3]:
            with self.subTest(extra=extra):
                result = self.observer().evaluate(sample(5), clock(5, wall_extra=extra))
                self.assertIn('clock_discontinuity', result['failures'])
                if extra < 0:
                    self.assertIn('clock_moved_backwards', result['failures'])

    def test_long_sampling_gap_without_clock_jump(self):
        result = self.observer().evaluate(sample(20), clock(20))
        self.assertIn('sampling_gap_exceeded', result['failures'])
        self.assertNotIn('clock_discontinuity', result['failures'])

    def test_fresh_publication_and_advancing_revision_cannot_hide_old_source(self):
        observer = self.observer()
        for second in [0, 5]:
            value = sample(second)
            value['feature']['eligibility']['source_age_ms'] = 3600000
            result = observer.evaluate(value, clock(second))
            self.assertIn('market_source_stale_or_invalid', result['failures'])
            self.assertNotIn('feature_publication_stale_or_invalid', result['failures'])
            self.assertNotIn('durable_minute_progress_stalled', result['failures'])

    def test_expiration_during_delivery_is_checked_independently(self):
        value = sample()
        value['feature']['eligibility']['source_age_ms'] = 119900
        value['feature']['eligibility']['feeds'][0]['age_ms'] = 119900
        result = self.observer().evaluate(value, clock())
        self.assertIn('market_source_stale_or_invalid', result['failures'])
        self.assertIn('feed_unavailable:binance:spot', result['failures'])

    def test_missing_source_future_cutoff_and_freshness_boundaries(self):
        for age in [None, -1, 120000]:
            with self.subTest(age=age):
                value = sample()
                value['feature']['eligibility']['source_age_ms'] = age
                self.assertIn('market_source_stale_or_invalid', self.observer().evaluate(value, clock())['failures'])
        value = sample()
        value['feature']['input_cutoff_ms'] += 1000
        self.assertIn('feature_input_cutoff_invalid', self.observer().evaluate(value, clock())['failures'])
        value = sample()
        value['feature']['published_at_ms'] -= 3000
        self.assertIn('feature_publication_stale_or_invalid', self.observer().evaluate(value, clock())['failures'])

    def test_each_required_feed_is_independently_enforced(self):
        for index, key in enumerate(CRITERIA['required_feeds']):
            for fault in ['missing', 'disconnected', 'stale', 'negative', 'null', 'false_fresh']:
                with self.subTest(key=key, fault=fault):
                    value = sample()
                    feeds = value['feature']['eligibility']['feeds']
                    if fault == 'missing':
                        feeds.pop(index)
                    elif fault == 'disconnected':
                        feeds[index]['connected'] = False
                    elif fault == 'false_fresh':
                        feeds[index]['fresh'] = False
                    else:
                        feeds[index]['age_ms'] = {'stale': 120001, 'negative': -1, 'null': None}[fault]
                    observer = self.observer()
                    result = observer.evaluate(value, clock())
                    self.assertIn('feed_unavailable:' + key, result['failures'])
                    self.assertEqual(observer.feed_samples[key]['rejected'], 1)

    def test_collection_and_decision_acceptance_are_explicit(self):
        for required in [False, True]:
            observer = self.observer(require_eligible=required)
            for second in range(0, 601, 5):
                value = sample(second)
                value['feature']['eligibility'].update(eligible_for_decision=False, reasons=['incomplete_feature_warmup'])
                observer.evaluate(value, clock(second))
            report = observer.report(600, finished=True)
            self.assertEqual(report['passed'], not required)
            self.assertFalse(report['decision_ready'])
            self.assertEqual('decision_ineligible' in report['failures'], required)

    def test_failure_survives_later_healthy_samples(self):
        observer = self.observer()
        value = sample()
        value['failures'] = ['observation_unavailable']
        observer.evaluate(value, clock())
        for second in range(5, 601, 5):
            observer.evaluate(sample(second), clock(second))
        report = observer.report(600, finished=True)
        self.assertFalse(report['passed'])
        self.assertIn('observation_unavailable', report['failures'])
        self.assertFalse(report['extended_soak_completed'])

    def test_journal_stall_revision_regression_and_missing_latency(self):
        observer = self.observer()
        observer.evaluate(sample(), clock())
        for second in [5, 10, 15]:
            value = sample(second)
            value['collection']['revisions_committed'] = 100
            result = observer.evaluate(value, clock(second))
        self.assertIn('durable_minute_progress_stalled', result['failures'])
        value = sample(20)
        value['collection']['revisions_committed'] = 99
        value.pop('receipt_to_commit_p99_seconds')
        result = observer.evaluate(value, clock(20))
        self.assertIn('durable_revision_regressed', result['failures'])
        self.assertIn('durable_latency_unavailable', result['failures'])

    def test_interrupt_cannot_pass(self):
        observer = self.observer()
        observer.evaluate(sample(), clock())
        self.assertIn('observation_interrupted', observer.report(600, finished=True, interrupted=True)['failures'])

    def test_cli_persists_unavailable_sample_and_refuses_reusing_run(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / 'run'
            command = [sys.executable, str(ROOT / 'scripts/collection_soak.py'), '--seconds', '1',
                       '--features', '--api', 'http://127.0.0.1:1', '--output', str(output)]
            result = subprocess.run(command, capture_output=True, timeout=10)
            self.assertEqual(result.returncode, 1)
            report = json.loads((output / 'report.json').read_text())
            self.assertFalse(report['passed'])
            self.assertIn('observation_unavailable', report['failures'])
            evidence = (output / 'samples.jsonl').read_bytes()
            self.assertIn(b'observation_unavailable', evidence)
            retry = subprocess.run(command, capture_output=True, timeout=5)
            self.assertNotEqual(retry.returncode, 0)
            self.assertEqual(evidence, (output / 'samples.jsonl').read_bytes())


class GatedCollectionTests(unittest.TestCase):
    def test_real_label_is_required_before_soak(self):
        def response(eligible):
            return BytesIO(json.dumps({'input_cutoff_ms': 42, 'eligibility': {
                'eligible_for_decision': eligible, 'reasons': []}}).encode())

        client = Mock()
        client.open.side_effect = [response(False), response(True), response(True)]
        identity = Mock(evidence={'pid': 123})
        quote = {'liquidity': 'observed_best_bid_ask'}
        label = {'entry': quote, 'exit': quote}
        with (
            tempfile.TemporaryDirectory() as tmp,
            patch.object(gate.urllib.request, 'build_opener', return_value=client),
            patch.object(gate.time, 'sleep') as sleep,
            patch.object(gate, 'collector_identity', return_value=identity),
            patch.object(gate, 'observe') as observe,
            patch.object(gate, 'audited', side_effect=[{'first_matched_label': None},
                                                       {'first_matched_label': label}]),
        ):
            observe.return_value.wait.return_value = 0
            _, probe = gate.wait_for_label(Path(tmp), Path('flat.json'))
            self.assertEqual(json.loads((probe / 'matched-label.json').read_text())['label'], label)
            self.assertEqual(observe.call_count, 2)
            sleep.assert_called_once_with(60)
            self.assertEqual(identity.check.call_count, 2)

    def test_completed_run_is_idempotent(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(gate, 'wait_for_label') as gate_check:
            root = Path(tmp)
            (root / 'result.json').write_text('{}')
            gate.run(root, root / 'flat.json')
            gate_check.assert_not_called()


if __name__ == '__main__':
    unittest.main()
