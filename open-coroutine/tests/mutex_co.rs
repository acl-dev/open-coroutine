#![cfg(unix)]
include!("../examples/mutex_co.rs");

#[test]
fn mutex_co() {
    main();
}
