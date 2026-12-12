//! `log` crate integration.
//!
//! The framework emits records through the standard [`log`] macros, so this
//! module installs the sink as the process logger. A logger installed by the
//! application before [`super::init`] is left untouched, which keeps the
//! framework out of the way when the application already routes `log`.

use super::{LOGGER, Level};
use std::sync::atomic::{AtomicBool, Ordering};

static INSTALLED: AtomicBool = AtomicBool::new(false);
static BRIDGE: Bridge = Bridge;

#[derive(Debug)]
struct Bridge;

const fn level(level: log::Level) -> Level {
    match level {
        log::Level::Error => Level::Error,
        log::Level::Warn => Level::Warn,
        log::Level::Info => Level::Info,
        log::Level::Debug | log::Level::Trace => Level::Debug,
    }
}

impl log::Log for Bridge {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        LOGGER.get().is_some_and(|logger| {
            (level(metadata.level()) as u8) >= logger.level.load(Ordering::Relaxed)
        })
    }

    fn log(&self, record: &log::Record<'_>) {
        super::log(
            level(record.level()),
            *record.args(),
            record.file().unwrap_or("unknown"),
            record.line().unwrap_or(0),
        );
    }

    fn flush(&self) {
        super::flush();
    }
}

pub(crate) fn install() {
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    if log::set_logger(&BRIDGE).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}
