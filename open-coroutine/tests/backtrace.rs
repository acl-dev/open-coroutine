include!("../examples/backtrace.rs");

// todo enable this
#[ignore = "backtrace is not stable in CI"]
#[test]
fn backtrace() {
    main();
}
