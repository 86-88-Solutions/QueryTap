mod common;

use querytap_detect::{Detector, Rule, Rules};
use querytap_proxy::Event;

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_loop_of_single_row_selects_is_one_burst() {
    let mut proxy = common::start(1024).await;
    let client = proxy.client().await;
    for id in 1..=15i32 {
        client
            .query("select $1::int as id order by 1 limit 1", &[&id])
            .await
            .unwrap();
    }
    let seen = std::cell::Cell::new(0);
    let events = proxy
        .until(|e| {
            seen.set(
                seen.get() + usize::from(matches!(e, Event::Query(q) if q.sql.contains("limit 1"))),
            );
            seen.get() == 15
        })
        .await;

    let mut detector = Detector::new(Rules {
        n_plus_one_window_ms: 5_000,
        ..Rules::default()
    });
    let mut opened = 0;
    let mut last = None;
    for q in events.iter().filter_map(|e| match e {
        Event::Query(q) if q.sql.contains("limit 1") => Some(q),
        _ => None,
    }) {
        let a = detector.check(q.connection, q.started_at_ms, q.duration_us, &q.sql);
        opened += a.issues.iter().filter(|i| i.rule == Rule::NPlusOne).count();
        last = a.burst;
    }
    assert_eq!(opened, 1);
    assert_eq!(last.map(|b| b.count), Some(15));
}
