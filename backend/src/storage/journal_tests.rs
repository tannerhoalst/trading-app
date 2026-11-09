use super::journal::*;
use crate::domain::{MarketKind, NormalizedTrade, Venue};
use std::{fs::OpenOptions, io::Write};

fn trade() -> Event {
    Event::Trade {
        trade: NormalizedTrade {
            id: Some("exchange-id-42".into()),
            count: 1,
            venue: Venue::Bybit,
            market: MarketKind::Spot,
            price: 100.,
            quantity_base: 2.,
            is_buy: true,
            timestamp_ms: 60_001,
        },
    }
}
#[tokio::test]
async fn identities_receipt_times_and_duplicate_deliveries_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::open(dir.path(), "BTCUSDT").unwrap();
    assert!(Journal::open(dir.path(), "BTCUSDT").is_err());
    journal.enqueue(trade(), 123_456).await.unwrap();
    let through = journal.append_committed(trade(), 123_457).await.unwrap();
    drop(journal);
    let journal = Journal::open(dir.path(), "BTCUSDT").unwrap();
    assert_eq!(journal.committed_sequence(), through);
    let mut records = Vec::new();
    visit(dir.path(), "BTCUSDT", u64::MAX, |r| {
        records.push(r);
        Ok(())
    })
    .unwrap();
    let records: Vec<_> = records
        .into_iter()
        .filter(|r| matches!(r.event, Event::Trade { .. }))
        .collect();
    assert_eq!(records[0].received_at_ms, 123_456);
    assert_eq!(records[1].received_at_ms, 123_457);
    let Event::Trade { trade } = &records[1].event else {
        panic!("missing trade")
    };
    assert_eq!(trade.id.as_deref(), Some("exchange-id-42"));
    assert!(records[1].sequence > records[0].sequence);
    assert!(records
        .iter()
        .all(|r| r.durable_at_ms >= Some(r.appended_at_ms)));
}
#[tokio::test]
async fn torn_tail_is_recovered_but_interior_corruption_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::open(dir.path(), "BTCUSDT").unwrap();
    journal.append_committed(trade(), 1).await.unwrap();
    drop(journal);
    let path = segments(dir.path()).unwrap().remove(0);
    let committed = std::fs::read(&path).unwrap();
    OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"{\"torn\":")
        .unwrap();
    let journal = Journal::open(dir.path(), "BTCUSDT").unwrap();
    assert_eq!(journal.committed_sequence(), 2);
    assert_eq!(std::fs::read(&path).unwrap(), committed);
    drop(journal);
    let corrupt = String::from_utf8(committed)
        .unwrap()
        .replace("exchange-id-42", "exchange-id-43");
    std::fs::write(path, corrupt).unwrap();
    assert!(Journal::open(dir.path(), "BTCUSDT").is_err());
}
#[tokio::test]
async fn empty_rotated_segment_after_crash_keeps_the_chain() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::open(dir.path(), "BTCUSDT").unwrap();
    journal.append_committed(trade(), 1).await.unwrap();
    drop(journal);
    std::fs::File::create(dir.path().join(format!("{:020}.jsonl", 3))).unwrap();
    let journal = Journal::open(dir.path(), "BTCUSDT").unwrap();
    assert_eq!(journal.append_committed(trade(), 2).await.unwrap(), 4);
    visit(dir.path(), "BTCUSDT", u64::MAX, |_| Ok(())).unwrap();
}
#[tokio::test]
#[ignore = "subprocess helper invoked by the forced-crash acceptance test"]
async fn crash_child() {
    let path = std::env::var("JOURNAL_CRASH_TEST_ROOT").unwrap();
    let journal = Journal::open(&path, "BTCUSDT").unwrap();
    journal.append_committed(trade(), 42).await.unwrap();
    std::fs::write(std::path::Path::new(&path).join("ack"), b"1").unwrap();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}
#[test]
fn acknowledged_records_survive_sigkill_and_backup_restoration() {
    let dir = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "storage::journal_tests::crash_child",
        ])
        .env("JOURNAL_CRASH_TEST_ROOT", dir.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !dir.path().join("ack").exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(dir.path().join("ack").exists(), "child never acknowledged");
    for path in segments(dir.path()).unwrap() {
        std::fs::copy(&path, backup.path().join(path.file_name().unwrap())).unwrap();
    }
    for root in [dir.path(), backup.path()] {
        let journal = Journal::open(root, "BTCUSDT").unwrap();
        assert_eq!(journal.committed_sequence(), 2);
        visit(root, "BTCUSDT", u64::MAX, |r| {
            if matches!(r.event, Event::Trade { .. }) {
                assert_eq!(r.received_at_ms, 42);
            }
            Ok(())
        })
        .unwrap();
    }
}

#[tokio::test]
async fn invalid_numeric_inputs_cannot_poison_a_durable_journal() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::open(dir.path(), "BTCUSDT").unwrap();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(journal
            .append_committed(
                Event::OpenInterest {
                    venue: Venue::Okx,
                    value_base: value,
                    exchange_time_ms: 1
                },
                1
            )
            .await
            .is_err());
    }
    assert_eq!(journal.committed_sequence(), 0);
    journal.append_committed(trade(), 1).await.unwrap();
    drop(journal);
    assert_eq!(
        Journal::open(dir.path(), "BTCUSDT")
            .unwrap()
            .committed_sequence(),
        2
    );
}
