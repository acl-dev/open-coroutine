#![cfg(all(target_vendor = "apple", not(feature = "preemptive")))]

include!("../examples/std_condvar_co.rs");

#[test]
fn std_condvar_co() {
    main();
}
