#![cfg(feature = "log")]

use open_coroutine::Config;
use open_coroutine::log::{Level, LogConfig};
use std::time::Duration;

#[test]
fn typed_config_reaches_the_dll_logger() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("open-coroutine-ffi-log-{}", std::process::id()));
    _ = std::fs::remove_dir_all(&dir);
    let config = LogConfig {
        dir: dir.clone(),
        prefix: "ffi".into(),
        level: Level::Info,
        flush_interval: Duration::from_millis(1),
        ..LogConfig::default()
    };
    open_coroutine::log::init(&config);
    open_coroutine::init(Config::default());
    // `EventLoops::init` runs inside the hook library and logs through the
    // DLL's own core copy; the exe-side core copy has no writer by design.
    std::thread::sleep(Duration::from_millis(200));
    open_coroutine::shutdown();

    let content = std::fs::read_to_string(dir.join("ffi.log"))?;
    assert!(
        content.contains("open-coroutine init with Config"),
        "unexpected log content: {content}"
    );
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
