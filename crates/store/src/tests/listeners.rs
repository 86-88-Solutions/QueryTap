use super::*;

#[test]
fn saves_updates_and_deletes_listeners() {
    let mut store = Store::open_in_memory().unwrap();
    let def = ListenerDef {
        id: 0,
        name: "orders-db".into(),
        engine: querytap_proxy::Engine::Postgres,
        bind_host: "127.0.0.1".into(),
        bind_port: 6543,
        upstream_host: "localhost".into(),
        upstream_port: 5432,
        auto_start: true,
        tls_mode: "verify".into(),
        tls_ca_file: "/etc/ca.pem".into(),
        tls_client_cert: String::new(),
        tls_client_key: String::new(),
        client_tls: "allow".into(),
        client_tls_source: "ca".into(),
        client_tls_cert: "/etc/my-ca.pem".into(),
        client_tls_key: "/etc/my-ca.key".into(),
        capture: CaptureLevel::Responses,
    };
    let saved = store.save_listener(&def).unwrap();
    assert!(saved.id > 0);
    let renamed = ListenerDef {
        name: "orders".into(),
        engine: querytap_proxy::Engine::MySql,
        ..saved.clone()
    };
    assert_eq!(store.save_listener(&renamed).unwrap().id, saved.id);
    assert_eq!(store.listeners().unwrap(), vec![renamed]);

    store.insert(&[query(1, 1, "select 1")]).unwrap();
    store.delete_listener(saved.id).unwrap();
    assert!(store.listeners().unwrap().is_empty());
    assert_eq!(store.usage().unwrap().queries, 1);
}

#[test]
fn sql_server_listeners_read_t_sql() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .conn
        .execute(
            "insert into listeners (id, name, engine, bind_host, bind_port, upstream_host, upstream_port, auto_start)
             values (1, 'shop', 'sqlserver', '127.0.0.1', 14330, 'db', 1433, 0)",
            [],
        )
        .unwrap();
    store.load_dialects().unwrap();
    store
        .insert(&[query(1, 1, "SET NOCOUNT ON; delete [Orders]")])
        .unwrap();
    let record = &store.queries(&latest(1)).unwrap()[0];
    assert_eq!(
        record.issues[0].rule,
        querytap_detect::Rule::WriteWithoutWhere
    );
}
