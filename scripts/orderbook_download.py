#!/usr/bin/env python3
"""Download explicit CryptoHFTData Binance BTC perpetual hours; never substitute trades or another venue."""
import argparse
import hashlib
import json
import os
import uuid
from pathlib import Path
import urllib.error
import urllib.parse
import urllib.request


def download(hour, directory):
    # Parse rather than interpolate arbitrary provider paths.
    from datetime import datetime
    parsed = datetime.strptime(hour, '%Y-%m-%dT%H')
    key = f'binance_futures/{parsed:%Y-%m-%d/%H}/BTCUSDT_orderbook.parquet'
    destination = directory / f'{parsed:%Y-%m-%dT%H}-BTCUSDT.parquet'
    temporary = destination.with_suffix(f'.{uuid.uuid4().hex}.partial')
    if destination.exists():
        raise ValueError(f'{destination} exists; use a new directory to check upstream revisions')
    request = urllib.request.Request('https://api.cryptohftdata.com/v1/download?' + urllib.parse.urlencode({'file': key}))
    digest = hashlib.sha256()
    size = 0
    try:
        with urllib.request.urlopen(request, timeout=60) as response, temporary.open('xb') as output:
            while block := response.read(1024 * 1024):
                size += len(block)
                if size > 512 * 1024 * 1024:
                    raise ValueError('archive exceeds 512 MiB qualification limit')
                digest.update(block)
                output.write(block)
            output.flush()
            os.fsync(output.fileno())
        with temporary.open('rb') as source:
            if source.read(4) != b'PAR1':
                raise ValueError('not plain Parquet (some older archives have an outer zstd wrapper); decode and verify explicitly')
        os.link(temporary, destination)
        temporary.unlink()
        metadata = {'provider': 'CryptoHFTData', 'key': key, 'sha256': digest.hexdigest(), 'bytes': size,
                    'downloaded_at_ms': __import__('time').time_ns() // 1000000}
        destination.with_suffix('.source.json').write_text(json.dumps(metadata, indent=2) + '\n')
        print(json.dumps({'path': str(destination), **metadata}), flush=True)
    finally:
        temporary.unlink(missing_ok=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('hours', nargs='+', help='UTC YYYY-MM-DDTHH, in replay order')
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    for hour in args.hours:
        try:
            download(hour, args.directory)
        except (ValueError, OSError, urllib.error.URLError) as error:
            parser.exit(1, f'{hour}: {error}\n')
