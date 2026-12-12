#![cfg(all(unix, feature = "log"))]

use open_coroutine_core::common::log::{LogConfig, init};
use std::path::PathBuf;

fn temp_dir() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "open-coroutine-log-crash-{}-{nanos}",
        std::process::id()
    ))
}

#[test]
fn crash_handler_writes_the_fatal_file() {
    let dir = temp_dir();
    if std::env::var_os("OC_CRASH_CHILD").is_some() {
        let dir = std::env::var_os("OC_CRASH_DIR").expect("child dir");
        let config = LogConfig {
            dir: PathBuf::from(dir),
            prefix: "crash".into(),
            ..LogConfig::default()
        };
        init(config).expect("init logger");
        std::process::abort();
    }

    _ = std::fs::remove_dir_all(&dir);
    let status = std::process::Command::new(std::env::current_exe().expect("test exe"))
        .arg("--exact")
        .arg("crash_handler_writes_the_fatal_file")
        .arg("--nocapture")
        .env("OC_CRASH_CHILD", "1")
        .env("OC_CRASH_DIR", &dir)
        .status()
        .expect("spawn crash child");
    assert!(!status.success(), "child should have aborted");

    let fatal = std::fs::read_to_string(dir.join("crash.fatal")).expect("fatal file");
    assert!(
        fatal.contains("SIGABRT"),
        "crash handler did not write the signal: {fatal}"
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn fatal_writes_the_record_once() {
    let dir = temp_dir();
    if std::env::var_os("OC_FATAL_CHILD").is_some() {
        let dir = std::env::var_os("OC_FATAL_DIR").expect("child dir");
        let config = LogConfig {
            dir: PathBuf::from(dir),
            prefix: "fatal".into(),
            ..LogConfig::default()
        };
        init(config).expect("init logger");
        open_coroutine_core::fatal!("fatal-record");
    }

    _ = std::fs::remove_dir_all(&dir);
    let status = std::process::Command::new(std::env::current_exe().expect("test exe"))
        .arg("--exact")
        .arg("fatal_writes_the_record_once")
        .arg("--nocapture")
        .env("OC_FATAL_CHILD", "1")
        .env("OC_FATAL_DIR", &dir)
        .status()
        .expect("spawn fatal child");
    assert!(!status.success(), "child should have aborted");

    let fatal = std::fs::read_to_string(dir.join("fatal.fatal")).expect("fatal file");
    assert!(
        fatal.contains("fatal-record"),
        "fatal record missing: {fatal}"
    );
    assert_eq!(
        fatal.matches("SIGABRT").count(),
        0,
        "fatal! must not be logged twice: {fatal}"
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}
