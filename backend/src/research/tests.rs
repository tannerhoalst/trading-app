use super::*;
pub(super) fn row(price: f64) -> TotalData {
    serde_json::from_value(
        serde_json::json!({"candle_open_time":60,"current_time":60001,
        "candle":{"open":price,"high":price,"low":price,"close":price,"volume":1},
        "open_interest":0,"cumulative_perp_volume_delta":0,"cumulative_spot_volume_delta":0}),
    )
    .unwrap()
}
#[tokio::test]
async fn later_corrections_cannot_change_earlier_knowledge_or_pinned_versions() {
    let directory = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let journal = Journal::open(directory.path(), "BTCUSDT").unwrap();
    let start = crate::domain::time::current_unix_time() + 10_000;
    journal
        .append_committed(
            Event::Minutes {
                rows: vec![row(100.)],
                raw_committed_through: 0,
                feed_health: None,
                reason: "live".into(),
            },
            start,
        )
        .await
        .unwrap();
    let first = as_of(directory.path(), "BTCUSDT", start, 2).unwrap();
    let immutable = export(&first, output.path()).unwrap();
    journal
        .append_committed(
            Event::Minutes {
                rows: vec![row(1000.)],
                raw_committed_through: 0,
                feed_health: None,
                reason: "correction".into(),
            },
            start + 1000,
        )
        .await
        .unwrap();
    let earlier = as_of(directory.path(), "BTCUSDT", start + 500, 4).unwrap();
    let pinned = as_of(directory.path(), "BTCUSDT", start + 2000, 2).unwrap();
    let later = as_of(directory.path(), "BTCUSDT", start + 2000, 4).unwrap();
    assert_eq!(earlier.rows[0].candle.close, 100.);
    assert_eq!(pinned.rows[0].candle.close, 100.);
    assert_eq!(later.rows[0].candle.close, 1000.);
    assert_eq!(earlier.journal_hash, first.journal_hash);
    assert_eq!(export(&first, output.path()).unwrap(), immutable);
    assert_ne!(export(&later, output.path()).unwrap(), immutable);
    assert!(as_of(directory.path(), "BTCUSDT", start - 1, 2)
        .unwrap()
        .rows
        .is_empty());
}
#[tokio::test]
async fn minute_commit_fences_raw_inputs_and_restored_copy_is_identical() {
    let dir = tempfile::tempdir().unwrap();
    let restored = tempfile::tempdir().unwrap();
    let research = Research::open(dir.path(), "BTCUSDT").unwrap();
    research
        .events
        .enqueue(
            Event::Feed {
                venue: crate::domain::Venue::Okx,
                market: crate::domain::MarketKind::Spot,
                status: "disconnected".into(),
            },
            42,
        )
        .await
        .unwrap();
    let sequence = research.commit(vec![row(12.)], "test").await.unwrap();
    let records = records(research.minutes.directory(), "BTCUSDT", 0, sequence, 1).unwrap();
    let Event::Minutes {
        raw_committed_through,
        ..
    } = records[0].event
    else {
        panic!("expected minutes")
    };
    assert_eq!(raw_committed_through, 2);
    let before = as_of(research.minutes.directory(), "BTCUSDT", u64::MAX, sequence).unwrap();
    drop(research);
    for name in ["events", "minutes"] {
        let destination = restored.path().join("research/six-venues").join(name);
        std::fs::create_dir_all(&destination).unwrap();
        for path in journal::segments(&dir.path().join("research/six-venues").join(name)).unwrap() {
            std::fs::copy(&path, destination.join(path.file_name().unwrap())).unwrap();
        }
    }
    let research = Research::open(restored.path(), "BTCUSDT").unwrap();
    let after = as_of(
        research.minutes.directory(),
        "BTCUSDT",
        u64::MAX,
        research.minutes.committed_sequence(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&before).unwrap(),
        serde_json::to_vec(&after).unwrap()
    );
}
