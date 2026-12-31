use super::*;

#[test]
fn masked_values_never_reach_the_store() {
    let reply = [
        row_description(&["name", "email"]),
        data_row(&["ann", "ann@example.com"]),
        tag("SELECT 1"),
        msg(b'Z', b"I"),
    ]
    .concat();

    let simple = msg(
        b'Q',
        &cstrs(&[
            "select name, email from users where password = 'hunter2' and note = '4111 1111 1111 1111'",
        ]),
    );
    let store = capture_and_store(CaptureLevel::Responses, &simple, &reply);
    let stored = everything_stored(&store);
    assert!(
        stored.contains("password = '***'"),
        "password was not masked"
    );
    for secret in ["hunter2", "4111", "ann@example.com"] {
        assert!(!stored.contains(secret), "a secret reached the store");
    }
    assert!(stored.contains("ann"));

    let extended_reply = [
        msg(b'1', b""),
        msg(b'2', b""),
        reply[..reply.len() - 6].to_vec(),
        msg(b'Z', b"I"),
    ]
    .concat();
    let client = extended("select name, email from users where token = $1", "tok-123");
    let store = capture_and_store(CaptureLevel::Responses, &client, &extended_reply);
    let stored = everything_stored(&store);
    for secret in ["tok-123", "ann@example.com"] {
        assert!(!stored.contains(secret), "a secret reached the store");
    }
    let record = &store.queries(&latest(1)).unwrap()[0];
    assert_eq!(record.params, vec![Some("***".to_string())]);
    assert_eq!(
        record.response.as_ref().unwrap().rows[0][0].as_deref(),
        Some("ann")
    );
}

#[test]
fn capture_level_limits_what_is_stored() {
    let client = extended("select name from users where id = $1", "42");
    let server = [
        msg(b'1', b""),
        msg(b'2', b""),
        row_description(&["name"]),
        data_row(&["ann"]),
        tag("SELECT 1"),
        msg(b'Z', b"I"),
    ]
    .concat();
    let full = &capture_and_store(CaptureLevel::Responses, &client, &server)
        .queries(&latest(1))
        .unwrap()[0];
    assert_eq!(full.params, vec![Some("42".to_string())]);
    assert!(full.response.is_some());

    let none = &capture_and_store(CaptureLevel::Statements, &client, &server)
        .queries(&latest(1))
        .unwrap()[0];
    assert!(none.params.is_empty() && none.response.is_none());
    assert_eq!(none.rows, Some(1));
}

#[test]
fn masking_settings_default_to_rules_and_persist() {
    let store = Store::open_in_memory().unwrap();
    let first = store.masking().unwrap();
    assert_eq!(first.rules, MaskConfig::default().rules);
    assert_eq!(first.mode, MaskMode::Rules);
    // The keyed-hash key is made once and kept out of the saved settings.
    let key = first.hash_key.unwrap();
    assert_eq!(store.masking().unwrap().hash_key, Some(key));

    let off = MaskConfig {
        mode: MaskMode::Off,
        rules: vec![querytap_proxy::MaskRule::new(
            querytap_proxy::MaskMatch::ColumnEquals("pin".into()),
        )],
        ..MaskConfig::default()
    };
    store.set_masking(&off).unwrap();
    let saved: String = store
        .conn
        .query_row(
            "select value from settings where key = 'masking'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    assert!(!saved.contains(&hex) && !saved.contains("hash"), "{saved}");
    let back = store.masking().unwrap();
    assert_eq!((back.mode, back.rules), (off.mode, off.rules));
    assert_eq!(back.hash_key, Some(key));
}

#[test]
fn old_masking_settings_read_as_rules() {
    let store = Store::open_in_memory().unwrap();
    store
        .conn
        .execute(
            "insert into settings (key, value) values ('masking', '{\"mode\":\"rules\",\"columns\":[\"pin\"],\"patterns\":[\"^sk_\"]}')",
            [],
        )
        .unwrap();
    let masking = store.masking().unwrap();
    assert_eq!(
        masking.rules,
        vec![
            querytap_proxy::MaskRule::new(querytap_proxy::MaskMatch::ColumnContains("pin".into())),
            querytap_proxy::MaskRule::new(querytap_proxy::MaskMatch::ValueRegex("^sk_".into())),
        ]
    );
    assert!(masking.columns.is_empty());
}

#[test]
fn rewrite_masks_stored_queries_and_drops_matches() {
    use querytap_proxy::{MaskAction, MaskMatch, MaskRule};
    let mut store = Store::open_in_memory().unwrap();
    let off = MaskConfig {
        mode: MaskMode::Off,
        ..MaskConfig::default()
    };
    store.set_masking(&off).unwrap();
    store
        .insert(&[
            opened(1),
            query(1, 1, "select 1 from users where nickname = 'ann'"),
            query(1, 2, "select 1 /* secret-job */"),
            query(1, 3, "select 2"),
        ])
        .unwrap();
    let rules = MaskConfig {
        mode: MaskMode::Rules,
        rules: vec![
            MaskRule::new(MaskMatch::ColumnEquals("nickname".into())),
            MaskRule {
                action: MaskAction::Drop,
                ..MaskRule::new(MaskMatch::Comment("secret-job".into()))
            },
        ],
        ..MaskConfig::default()
    };
    let capture = Capture::for_listener(CaptureLevel::Parameters, &rules, Some(1)).unwrap();
    let done = store
        .rewrite_masked(|_| capture.clone(), &Default::default())
        .unwrap();
    assert_eq!((done.checked, done.changed, done.dropped), (3, 1, 1));
    let sqls: Vec<String> = store
        .queries(&latest(10))
        .unwrap()
        .into_iter()
        .map(|q| q.sql.to_string())
        .collect();
    assert_eq!(
        sqls,
        ["select 2", "select 1 from users where nickname = '***'"]
    );
}

fn msg(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut m = vec![tag];
    m.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
    m.extend_from_slice(body);
    m
}

fn cstrs(parts: &[&str]) -> Vec<u8> {
    parts.iter().flat_map(|p| p.bytes().chain([0])).collect()
}

fn row_description(columns: &[&str]) -> Vec<u8> {
    let mut body = (columns.len() as i16).to_be_bytes().to_vec();
    for name in columns {
        body.extend(cstrs(&[name]));
        body.extend_from_slice(&[0; 6]);
        body.extend_from_slice(&25i32.to_be_bytes());
        body.extend_from_slice(&[0; 8]);
    }
    msg(b'T', &body)
}

fn data_row(values: &[&str]) -> Vec<u8> {
    let mut body = (values.len() as i16).to_be_bytes().to_vec();
    for v in values {
        body.extend_from_slice(&(v.len() as i32).to_be_bytes());
        body.extend_from_slice(v.as_bytes());
    }
    msg(b'D', &body)
}

fn extended(sql: &str, param: &str) -> Vec<u8> {
    let mut parse = cstrs(&["", sql]);
    parse.extend_from_slice(&0i16.to_be_bytes());
    let mut bind = cstrs(&["", ""]);
    bind.extend_from_slice(&0i16.to_be_bytes());
    bind.extend_from_slice(&1i16.to_be_bytes());
    bind.extend_from_slice(&(param.len() as i32).to_be_bytes());
    bind.extend_from_slice(param.as_bytes());
    bind.extend_from_slice(&0i16.to_be_bytes());
    let mut describe = vec![b'P'];
    describe.extend(cstrs(&[""]));
    let mut execute = cstrs(&[""]);
    execute.extend_from_slice(&0i32.to_be_bytes());
    [
        msg(b'P', &parse),
        msg(b'B', &bind),
        msg(b'D', &describe),
        msg(b'E', &execute),
        msg(b'S', b""),
    ]
    .concat()
}

/// Plays a session through the decoder with the default masking and stores what it reports.
fn capture_and_store(level: CaptureLevel, client: &[u8], server: &[u8]) -> Store {
    let capture = Capture::new(level, &MaskConfig::default()).unwrap();
    let mut session = Session::new(1, 1, capture);
    let mut events = Vec::new();
    session.frontend(client, &mut |e| events.push(e));
    session.backend(server, &mut |e| events.push(e));
    let mut store = Store::open_in_memory().unwrap();
    store.insert(&events).unwrap();
    store
}

fn everything_stored(store: &Store) -> String {
    store
        .conn
        .query_row(
            "select group_concat(sql || params || coalesce(response, '') || coalesce(error, ''))
             from queries",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn tag(tag: &str) -> Vec<u8> {
    msg(b'C', &cstrs(&[tag]))
}

#[test]
fn rewrites_named_parameters() {
    let mut store = Store::open_in_memory().unwrap();
    let Event::Query(mut q) = query(1, 1_000, "select 1 from users where pin = @p and id = @i")
    else {
        unreachable!()
    };
    q.params = vec![Some("7".into()), Some("1234".into())];
    q.param_names = vec!["@i".into(), "@p".into()];
    store.insert(&[Event::Query(q)]).unwrap();
    let config = MaskConfig {
        columns: vec!["pin".into()],
        ..MaskConfig::default()
    };
    let capture = Capture::new(CaptureLevel::Parameters, &config).unwrap();
    let engines = HashMap::from([(1, Engine::SqlServer)]);
    store.rewrite_masked(|_| capture.clone(), &engines).unwrap();
    let record = &store.queries(&latest(1)).unwrap()[0];
    assert_eq!(record.param_names, ["@i", "@p"]);
    assert_eq!(record.params, [Some("7".into()), Some("***".into())]);
}
