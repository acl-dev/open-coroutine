#![cfg(unix)]

include!("../examples/std_rwlock_co.rs");

#[test]
fn std_rwlock_co() {
    main();
}
