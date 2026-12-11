use super::*;

#[test]
fn writer_batches_events_until_the_channel_closes() {
    let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let (sink, rx) = querytap_proxy::channel(100);
    let (seen_tx, seen_rx) = std::sync::mpsc::channel();
    let writer = spawn_writer(store.clone(), rx, move |records| {
        seen_tx.send(records.len()).unwrap();
    });
    sink.send(opened(1));
    for i in 0..10 {
        sink.send(query(1, i, "select 1"));
    }
    drop(sink);
    writer.join().unwrap();
    assert_eq!(seen_rx.iter().sum::<usize>(), 10);
    assert_eq!(store.lock().unwrap().usage().unwrap().queries, 10);
}
