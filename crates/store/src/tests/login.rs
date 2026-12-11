use super::*;

#[test]
fn returns_the_login_of_a_connection() {
    let mut store = Store::open_in_memory().unwrap();
    store.insert(&[opened(7)]).unwrap();
    assert_eq!(
        store.connection_login(7).unwrap(),
        (Some("app".into()), Some("orders".into()))
    );
    assert_eq!(store.connection_login(99).unwrap(), (None, None));
}
