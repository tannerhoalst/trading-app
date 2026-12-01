# BTC research readiness replay

This recording covers November 28, 2026, from 11:10 to 13:10 UTC. It was exported from a copy of the durable collector journals. The compiled tape contains 28,759 recorded Binance perpetual best-bid/ask observations, two book disconnects, 24 scheduled five-minute feature publications and an ending clock event.

| Feature profile | Scheduled | Eligible at decision time | Matched entry and exit |
| --- | ---: | ---: | ---: |
| Binance OHLC | 24 | 9 | 7 |
| Full aggregate | 24 | 0 | 0 |

The OHLC profile rejected 15 publications for unverified prices. One eligible decision encountered a book gap and another reached the end of the recording before its exit. All aggregate publications had incomplete rolling warmup. Sixteen also had incomplete trade coverage in the decision candle. The archived Binance perpetual trade stream skipped 27 IDs in this interval. The recording predates periodic closed-price verification.

The two profiles used a one-day minimum training interval and a five-minute forecast horizon. This two-hour check produced zero training folds. The passive paper run used the OHLC profile and reproduced all 28,786 input events, including one simulated fill. The tape records displayed top-of-book liquidity. Execution costs and funding settlements are modeled.

## Reproduce

Run from the repository root. The archived reports pin the original evaluator and decision-file hashes. The current evaluator adds an eligibility flag to each decision and daily coverage to the report. These checks compare every archived decision field and the resulting label and rejection counts.

```bash
sample=artifacts/training-readiness/btc-20261128
work=$(mktemp -d)
mkdir "$work/tape"
cp "$sample/tape/manifest.json" "$work/tape/"
gzip -dc "$sample/tape/tape.jsonl.gz" > "$work/tape/tape.jsonl"
for profile in ohlc aggregate; do
  jq '.design' "$sample/$profile/evaluation.json" > "$work/$profile.json"
  node packages/trading-lab/cli.mjs evaluate --tape "$work/tape" \
    --design "$work/$profile.json" --output "$work/$profile" > /dev/null
  jq -es --slurpfile archived "$sample/$profile/decisions.jsonl" \
    'map(del(.eligible)) == $archived' "$work/$profile/decisions.jsonl" || exit 1
  jq -es 'map({decisions, labeled_rows, rejection_counts, folds}) | .[0] == .[1]' \
    "$work/$profile/evaluation.json" "$sample/$profile/evaluation.json" || exit 1
done
```
