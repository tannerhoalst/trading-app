#!/usr/bin/env python3
"""Verify saved eligible live book decisions against their exact durable journal prefixes."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile


def verify(root, executable):
    report = json.loads((root / 'probe.json').read_text())
    matches = 0
    with tempfile.TemporaryDirectory(prefix='book-replay-') as directory:
        for index, sample in enumerate(report['samples']):
            publication = sample['publication']
            if not publication['eligible']:
                continue
            receipt = publication['receipt']
            key = f"{receipt['segment']}:{receipt['offset']}:{receipt['sha256']}"
            output = Path(directory) / f'{index}.json'
            subprocess.run([str(executable), 'orderbook', 'replay-at', str(root / 'orderbook/live'),
                            key, str(publication.get('feature_as_of_ms', publication['served_at_ms'])),
                            str(output)], check=True, capture_output=True, text=True, timeout=60)
            replay = json.loads(output.read_text())
            if replay['artifact_sha256'] != publication['artifact_sha256']:
                raise ValueError('engine artifact mismatch')
            if replay['features'] != publication['features']:
                differing = [key for key in replay['features'] if replay['features'][key] != publication['features'][key]]
                raise ValueError(f'sample {index}: replay differs in {differing}')
            matches += 1
    if not matches:
        raise ValueError('no eligible decisions to verify')
    return {'eligible_live_decisions_replayed': matches, 'exact_feature_matches': matches,
            'artifact_sha256': report['artifact_sha256'],
            'cutoff': 'captured segment/offset/SHA-256 prefix',
            'as_of': 'original response feature evaluation time', 'later_inputs_excluded': True}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('probe_directory', type=Path)
    parser.add_argument('executable', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    result = verify(args.probe_directory, args.executable.resolve())
    args.output.write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result))
