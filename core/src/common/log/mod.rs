//! Process-wide logger.
//!
//! Producers format into a thread-local record, append it to one shared
//! buffer under a short lock, and wake a dedicated writer thread. The writer
//! swaps the buffer out and performs all file I/O through the original
//! syscalls in [`crate::common::constants`], so the hook never sees the
//! logger's own writes.
//!
//! The writer is started once per process by `EventLoops::init`; the exe-side
//! copy of the core never starts one, which keeps rotation single-writer.

mod compat;
mod config;
mod event;
mod panic;
mod sink;
mod sys;
mod time;

pub use config::{
    DEFAULT_FLUSH_INTERVAL, DEFAULT_MAX_BUFFER_SIZE, DEFAULT_MAX_FILE_NUM, DEFAULT_MAX_FILE_SIZE,
    DEFAULT_MAX_RECORD_SIZE, Level, LogConfig, LogConfigC, LogConfigFfi,
};

use crate::common::preempt::PreemptGuard;
use once_cell::sync::OnceCell;
use std::cell::RefCell;
use std::fmt;
use std::io::{self, Write as _};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

static LOGGER: OnceCell<Arc<Logger>> = OnceCell::new();
static PENDING_CONFIG: Mutex<Option<LogConfig>> = Mutex::new(None);
static WRITE_CB: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static RECORD: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[derive(Debug)]
struct Logger {
    config: LogConfig,
    level: AtomicU8,
    buffers: Mutex<Vec<u8>>,
    event: Arc<event::Event>,
    sink: Mutex<sink::FileSink>,
    stopping: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Logger {
    fn start(config: LogConfig) -> io::Result<Arc<Self>> {
        let event = Arc::new(event::Event::new()?);
        let sink = sink::FileSink::new(config.clone());
        let logger = Arc::new(Self {
            level: AtomicU8::new(config.level as u8),
            config,
            buffers: Mutex::new(Vec::new()),
            event: Arc::clone(&event),
            sink: Mutex::new(sink),
            stopping: AtomicBool::new(false),
            thread: Mutex::new(None),
        });
        let writer = Arc::clone(&logger);
        let handle = std::thread::Builder::new()
            .name(String::from("open-coroutine-log"))
            .spawn(move || run(&writer))?;
        *logger.thread.lock().unwrap_or_else(PoisonError::into_inner) = Some(handle);
        Ok(logger)
    }

    fn write(&self, level: Level, args: fmt::Arguments<'_>, file: &str, line: u32) {
        if (level as u8) < self.level.load(Ordering::Relaxed)
            || self.stopping.load(Ordering::Relaxed)
        {
            return;
        }
        // Keep the TLS buffer and the shared buffer from being re-entered by a
        // coroutine that the monitor suspends on this thread.
        let _preempt = PreemptGuard::new();
        let _ = RECORD.try_with(|cell| {
            let Ok(mut record) = cell.try_borrow_mut() else {
                return;
            };
            record.clear();
            time::format_into(&mut record, time::now());
            let thread = std::thread::current();
            let _ = write!(
                record,
                " [{}] [{}] {}:{} ",
                level.as_str(),
                thread.name().unwrap_or("unknown"),
                file,
                line
            );
            let _ = record.write_fmt(args);
            record.push(b'\n');
            let max = self.config.max_record_size;
            if record.len() > max {
                record.truncate(max.saturating_sub(4));
                record.extend_from_slice(b"...\n");
            }
            self.push(level, &record);
        });
    }

    fn push(&self, level: Level, record: &[u8]) {
        let max = self.config.max_buffer_size;
        let mut buffer = self.buffers.lock().unwrap_or_else(PoisonError::into_inner);
        if buffer.len().saturating_add(record.len()) > max {
            trim_front(&mut buffer);
        }
        if buffer.len().saturating_add(record.len()) > max {
            return;
        }
        buffer.extend_from_slice(record);
        let notify = level >= Level::Error || buffer.len().saturating_mul(2) >= max;
        drop(buffer);
        if notify {
            self.event.notify();
        }
    }

    fn drain(&self) {
        let mut data = {
            let mut buffer = self.buffers.lock().unwrap_or_else(PoisonError::into_inner);
            if buffer.is_empty() {
                return;
            }
            std::mem::take(&mut *buffer)
        };
        {
            let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
            sink.write(&data);
        }
        data.clear();
        let mut buffer = self.buffers.lock().unwrap_or_else(PoisonError::into_inner);
        if data.capacity() > buffer.capacity() {
            *buffer = data;
        }
    }

    fn flush(&self) {
        let _preempt = PreemptGuard::new();
        self.drain();
        self.sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flush();
    }

    fn stop(&self) {
        let already = self.stopping.swap(true, Ordering::AcqRel);
        self.event.notify();
        if already {
            return;
        }
        let handle = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = handle
            && handle.thread().id() != std::thread::current().id()
        {
            _ = handle.join();
        }
    }

    fn write_direct(&self, bytes: &[u8]) {
        match self.sink.try_lock() {
            Ok(mut sink) => {
                sink.write(bytes);
                sink.flush();
            }
            Err(_) => sys::write_stderr(bytes),
        }
    }

    fn write_fatal_record(&self, record: &[u8]) {
        let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        sink.write(record);
        sink.write_fatal(record);
        sink.flush();
    }
}

fn run(logger: &Logger) {
    loop {
        if logger.stopping.load(Ordering::Acquire) {
            break;
        }
        logger.event.wait(logger.config.flush_interval);
        logger.drain();
    }
    logger.drain();
    logger
        .sink
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .flush();
}

fn trim_front(buffer: &mut Vec<u8>) {
    let middle = buffer.len() / 2;
    if let Some(offset) = buffer[middle..].iter().position(|&byte| byte == b'\n') {
        let keep = middle + offset + 1;
        let tail = buffer.split_off(keep);
        buffer.clear();
        buffer.extend_from_slice(b"......\n");
        buffer.extend_from_slice(&tail);
    } else {
        buffer.clear();
    }
}

/// Initializes the logger, or updates the level if it is already running.
///
/// A configuration set by [`set_config`] before this call takes precedence
/// over `config`.
pub fn init(config: LogConfig) -> io::Result<()> {
    static INIT: Mutex<()> = Mutex::new(());
    let _guard = INIT.lock().unwrap_or_else(PoisonError::into_inner);
    if LOGGER.get().is_some() {
        return Ok(());
    }
    let config = PENDING_CONFIG
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or(config);
    let logger = Logger::start(config)?;
    _ = LOGGER.set(logger);
    panic::install();
    compat::install();
    Ok(())
}

/// Initializes the logger with [`LogConfig::default`].
pub fn init_default() -> io::Result<()> {
    init(LogConfig::default())
}

/// Stores a configuration to use when the logger is initialized later.
///
/// If the logger is already running only the level can be changed; the file
/// path, limits and rotation policy are fixed for the life of the process.
pub fn set_config(config: LogConfig) {
    if let Some(logger) = LOGGER.get() {
        logger.level.store(config.level as u8, Ordering::Relaxed);
    } else {
        *PENDING_CONFIG
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(config);
    }
}

/// Flushes pending records and stops the writer thread.
///
/// Idempotent. Records produced after shutdown are dropped.
pub fn shutdown() {
    if let Some(logger) = LOGGER.get() {
        logger.stop();
    }
}

/// Flushes pending records synchronously.
pub fn flush() {
    if let Some(logger) = LOGGER.get() {
        logger.flush();
    }
}

/// Installs a callback that receives every batch written by the logger.
///
/// The callback runs while the logger's sink lock is held, so it must not log
/// or flush.
pub fn set_write_cb(callback: Option<fn(&[u8])>) {
    WRITE_CB.store(
        callback.map_or(0, |callback| callback as usize),
        Ordering::Release,
    );
}

pub(crate) fn write_callback() -> Option<fn(&[u8])> {
    let address = WRITE_CB.load(Ordering::Acquire);
    if address == 0 {
        None
    } else {
        Some(unsafe { std::mem::transmute::<usize, fn(&[u8])>(address) })
    }
}

/// Emits a record. Called by the `log` crate bridge; no-op before [`init`].
pub fn log(level: Level, args: fmt::Arguments<'_>, file: &str, line: u32) {
    if let Some(logger) = LOGGER.get() {
        logger.write(level, args, file, line);
    }
}

/// Emits a fatal record, flushes everything, and aborts the process.
pub fn fatal(args: fmt::Arguments<'_>, file: &str, line: u32) -> ! {
    let mut record = Vec::new();
    time::format_into(&mut record, time::now());
    let thread = std::thread::current();
    let _ = write!(
        record,
        " [fatal] [{}] {}:{} ",
        thread.name().unwrap_or("unknown"),
        file,
        line
    );
    let _ = record.write_fmt(args);
    record.push(b'\n');
    if let Some(logger) = LOGGER.get() {
        logger.stop();
        logger.write_fatal_record(&record);
    } else {
        sys::write_stderr(&record);
    }
    panic::mark_fatal();
    std::process::abort();
}

#[cfg(test)]
mod tests {
    use super::{Level, LogConfig, init, log, set_config, shutdown};
    use std::io;

    #[test]
    fn filters_below_configured_level() -> io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("open-coroutine-log-filter-{}", std::process::id()));
        let config = LogConfig {
            dir: dir.clone(),
            prefix: "filter".into(),
            level: Level::Warn,
            flush_interval: std::time::Duration::from_millis(1),
            ..LogConfig::default()
        };
        set_config(config);
        init(LogConfig::default())?;
        log(Level::Info, format_args!("dropped-info"), "test", 1);
        log(Level::Warn, format_args!("kept-warn"), "test", 2);
        super::flush();
        shutdown();
        let content = std::fs::read_to_string(dir.join("filter.log"))?;
        assert!(!content.contains("dropped-info"));
        assert!(content.contains("kept-warn"));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
