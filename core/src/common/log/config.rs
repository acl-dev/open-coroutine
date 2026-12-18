//! Logger configuration.

use std::ffi::{CStr, CString, c_char};
use std::path::PathBuf;
use std::time::Duration;

/// Log severity, ordered from most to least verbose.
#[repr(u8)]
#[derive(Debug, Default, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub enum Level {
    /// Diagnostic events useful while developing.
    Debug = 0,
    /// Normal progress events.
    #[default]
    Info = 1,
    /// Recoverable problems.
    Warn = 2,
    /// Errors.
    Error = 3,
    /// Unrecoverable errors; the process aborts after writing one.
    Fatal = 4,
}

impl Level {
    /// Lowercase name used in log records.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
            Self::Fatal => "fatal",
        }
    }

    const fn from_u8(level: u8) -> Self {
        match level {
            0 => Self::Debug,
            2 => Self::Warn,
            3 => Self::Error,
            4 => Self::Fatal,
            // 1 is Info; anything out of range also falls back to Info.
            _ => Self::Info,
        }
    }
}

/// Default upper bound for a single log record.
pub const DEFAULT_MAX_RECORD_SIZE: usize = 4096;
/// Default upper bound for the pending log buffer.
pub const DEFAULT_MAX_BUFFER_SIZE: usize = 32 << 20;
/// Default upper bound for one log file.
pub const DEFAULT_MAX_FILE_SIZE: u64 = 256 << 20;
/// Default number of rotated files kept per prefix.
pub const DEFAULT_MAX_FILE_NUM: usize = 8;
/// Default interval between background flushes.
pub const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_millis(128);

/// Configuration of the process-wide logger.
#[derive(Debug, Clone)]
pub struct LogConfig {
    /// Records below this level are dropped.
    pub level: Level,
    /// Directory that holds log files.
    pub dir: PathBuf,
    /// File name prefix; files are named `<prefix>.log`, `<prefix>.log.list`,
    /// `<prefix>.fatal`.
    pub prefix: String,
    /// Records longer than this are truncated.
    pub max_record_size: usize,
    /// Maximum size of one log file before rotation.
    pub max_file_size: u64,
    /// Maximum number of rotated files kept.
    pub max_file_num: usize,
    /// Maximum size of the pending buffer before the oldest records are
    /// dropped.
    pub max_buffer_size: usize,
    /// Maximum delay between a log record and its write to disk.
    pub flush_interval: Duration,
    /// Also mirror records to stderr.
    pub console: bool,
    /// Rotate the active log file when the local calendar day changes.
    pub daily: bool,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: Level::Info,
            dir: PathBuf::from("logs"),
            prefix: default_prefix(),
            max_record_size: DEFAULT_MAX_RECORD_SIZE,
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_file_num: DEFAULT_MAX_FILE_NUM,
            max_buffer_size: DEFAULT_MAX_BUFFER_SIZE,
            flush_interval: DEFAULT_FLUSH_INTERVAL,
            console: true,
            daily: false,
        }
    }
}

fn default_prefix() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| String::from("open-coroutine"))
}

/// C-compatible view of [`LogConfig`] for the exe/DLL boundary.
///
/// String fields are borrowed for the duration of the call only; the callee
/// copies them. Use [`LogConfigFfi`] to build and own one safely.
#[repr(C)]
#[derive(Debug)]
pub struct LogConfigC {
    /// [`Level`] as a `u8`; out-of-range values mean [`Level::Info`].
    pub level: u8,
    /// NUL-terminated UTF-8 directory, or null for the default.
    pub dir: *const c_char,
    /// NUL-terminated UTF-8 prefix, or null for the default.
    pub prefix: *const c_char,
    /// See [`LogConfig::max_record_size`]; zero means the default.
    pub max_record_size: usize,
    /// See [`LogConfig::max_file_size`]; zero means the default.
    pub max_file_size: u64,
    /// See [`LogConfig::max_file_num`]; zero means the default.
    pub max_file_num: usize,
    /// See [`LogConfig::max_buffer_size`]; zero means the default.
    pub max_buffer_size: usize,
    /// See [`LogConfig::flush_interval`]; zero means the default.
    pub flush_interval_ms: u64,
    /// Non-zero mirrors records to stderr.
    pub console: u8,
    /// Non-zero rotates the active file daily.
    pub daily: u8,
}

/// Owns the strings referenced by a [`LogConfigC`].
#[derive(Debug)]
pub struct LogConfigFfi {
    _dir: CString,
    _prefix: CString,
    raw: LogConfigC,
}

impl LogConfigFfi {
    /// Copies `config` into a C-compatible form whose strings stay alive.
    #[must_use]
    pub fn new(config: &LogConfig) -> Self {
        let dir = CString::new(config.dir.to_string_lossy().as_bytes()).unwrap_or_default();
        let prefix = CString::new(config.prefix.as_bytes()).unwrap_or_default();
        let raw = LogConfigC {
            level: config.level as u8,
            dir: dir.as_ptr(),
            prefix: prefix.as_ptr(),
            max_record_size: config.max_record_size,
            max_file_size: config.max_file_size,
            max_file_num: config.max_file_num,
            max_buffer_size: config.max_buffer_size,
            flush_interval_ms: u64::try_from(config.flush_interval.as_millis()).unwrap_or(u64::MAX),
            console: u8::from(config.console),
            daily: u8::from(config.daily),
        };
        Self {
            _dir: dir,
            _prefix: prefix,
            raw,
        }
    }

    /// Raw configuration to pass across the FFI boundary.
    #[must_use]
    pub const fn as_ptr(&self) -> *const LogConfigC {
        &raw const self.raw
    }
}

impl LogConfigC {
    /// Copies this C view into an owned [`LogConfig`].
    ///
    /// # Safety
    ///
    /// `dir` and `prefix` must be null or point to valid NUL-terminated
    /// strings for the duration of the call.
    #[must_use]
    pub unsafe fn to_config(&self) -> LogConfig {
        let defaults = LogConfig::default();
        let mut config = defaults.clone();
        config.level = Level::from_u8(self.level);
        if !self.dir.is_null() {
            let dir = unsafe { CStr::from_ptr(self.dir) }.to_string_lossy();
            if !dir.is_empty() {
                config.dir = PathBuf::from(dir.as_ref());
            }
        }
        if !self.prefix.is_null() {
            let prefix = unsafe { CStr::from_ptr(self.prefix) }.to_string_lossy();
            if !prefix.is_empty() {
                config.prefix = prefix.into_owned();
            }
        }
        if self.max_record_size != 0 {
            config.max_record_size = self.max_record_size;
        }
        if self.max_file_size != 0 {
            config.max_file_size = self.max_file_size;
        }
        if self.max_file_num != 0 {
            config.max_file_num = self.max_file_num;
        }
        if self.max_buffer_size != 0 {
            config.max_buffer_size = self.max_buffer_size;
        }
        if self.flush_interval_ms != 0 {
            config.flush_interval = Duration::from_millis(self.flush_interval_ms);
        }
        config.console = self.console != 0;
        config.daily = self.daily != 0;
        config
    }
}

#[cfg(test)]
mod tests {
    use super::{Level, LogConfig, LogConfigFfi};

    #[test]
    fn default_mirrors_records_to_console() {
        assert!(LogConfig::default().console);
    }

    #[test]
    fn ffi_roundtrip_preserves_fields() {
        let config = LogConfig {
            level: Level::Warn,
            dir: "/tmp/open-coroutine-logs".into(),
            prefix: "unit".into(),
            max_record_size: 1024,
            max_file_size: 2048,
            max_file_num: 3,
            max_buffer_size: 8192,
            flush_interval: std::time::Duration::from_millis(7),
            console: true,
            daily: true,
        };
        let ffi = LogConfigFfi::new(&config);
        let decoded = unsafe { ffi.as_ptr().as_ref().expect("non-null").to_config() };
        assert_eq!(decoded.level, Level::Warn);
        assert_eq!(decoded.dir, config.dir);
        assert_eq!(decoded.prefix, config.prefix);
        assert_eq!(decoded.max_record_size, 1024);
        assert_eq!(decoded.flush_interval, std::time::Duration::from_millis(7));
        assert!(decoded.console);
        assert!(decoded.daily);
    }
}
