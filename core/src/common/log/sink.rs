//! File, console and fatal-log output.

use crate::common::log::config::LogConfig;
use crate::common::log::sys;
use crate::common::log::time;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io;
use std::path::PathBuf;

/// Owns the active log file and performs size/daily rotation.
#[derive(Debug)]
pub(crate) struct FileSink {
    config: LogConfig,
    file: Option<sys::File>,
    size: u64,
    day: u32,
    old_paths: VecDeque<PathBuf>,
    warned: bool,
}

impl FileSink {
    pub(crate) fn new(config: LogConfig) -> Self {
        Self {
            config,
            file: None,
            size: 0,
            day: 0,
            old_paths: VecDeque::new(),
            warned: false,
        }
    }

    fn active_path(&self) -> PathBuf {
        self.config.dir.join(format!("{}.log", self.config.prefix))
    }

    fn list_path(&self) -> PathBuf {
        self.config
            .dir
            .join(format!("{}.log.list", self.config.prefix))
    }

    fn fatal_path(&self) -> PathBuf {
        self.config
            .dir
            .join(format!("{}.fatal", self.config.prefix))
    }

    /// Opens the active file and loads the rotation list.
    pub(crate) fn open(&mut self) -> io::Result<()> {
        if let Err(error) = sys::create_dir_all(&self.config.dir) {
            let dir = self.config.dir.display().to_string();
            self.warn(format_args!(
                "open-coroutine: can not create log directory {dir}: {error}\n"
            ));
            return Err(error);
        }
        let path = self.active_path();
        let mut file = sys::File::open_append(&path)?;
        self.size = file.size().unwrap_or(0);
        self.day = time::day(time::now());
        self.file = Some(file);
        self.old_paths.clear();
        self.load_list();
        // A restarted process must not keep appending yesterday's records to
        // the file that is supposed to be rotated per day.
        if self.config.daily && self.size > 0 {
            let file_day = std::fs::metadata(&path)
                .and_then(|metadata| metadata.modified())
                .map_or(self.day, |modified| {
                    time::day(time::local_from_system(modified))
                });
            if file_day != self.day {
                self.rotate()?;
            }
        }
        Ok(())
    }

    fn load_list(&mut self) {
        let path = self.list_path();
        let Ok(mut file) = sys::File::open_read(&path) else {
            return;
        };
        let Ok(bytes) = file.read_to_end() else {
            return;
        };
        for line in String::from_utf8_lossy(&bytes).lines() {
            let line = line.trim();
            if !line.is_empty() {
                self.old_paths.push_back(PathBuf::from(line));
            }
        }
    }

    fn warn(&mut self, args: std::fmt::Arguments<'_>) {
        if self.warned {
            return;
        }
        self.warned = true;
        let mut message = String::new();
        let _ = message.write_fmt(args);
        sys::write_stderr(message.as_bytes());
    }

    /// Writes one batch of formatted records.
    pub(crate) fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Err(error) = self.write_file(bytes) {
            let path = self.active_path().display().to_string();
            self.warn(format_args!(
                "open-coroutine: can not write log file {path}: {error}\n"
            ));
        }
        if let Some(callback) = crate::common::log::write_callback() {
            // A misbehaving callback must not kill the writer thread.
            _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                callback(bytes);
            }));
        }
        if self.config.console {
            sys::write_stderr(bytes);
        }
    }

    fn write_file(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.file.is_none() {
            self.open()?;
        }
        if let Some(file) = self.file.as_mut() {
            file.write_all(bytes)?;
        }
        self.size = self
            .size
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        self.warned = false;
        self.maybe_rotate()
    }

    fn maybe_rotate(&mut self) -> io::Result<()> {
        let size_rotate = self.size >= self.config.max_file_size;
        let day_rotate = self.config.daily && time::day(time::now()) != self.day;
        if size_rotate || day_rotate {
            self.rotate()?;
        }
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        let current = self.active_path();
        let now = time::now();
        let stamp = time::rotation_stamp(now);
        let mut rotated = self
            .config
            .dir
            .join(format!("{}_{stamp}.log", self.config.prefix));
        let mut sequence = 0_u32;
        while rotated.exists() {
            sequence = sequence.saturating_add(1);
            rotated = self
                .config
                .dir
                .join(format!("{}_{stamp}_{sequence}.log", self.config.prefix));
        }
        self.file = None;
        if current.exists() {
            sys::rename(&current, &rotated)?;
            self.old_paths.push_back(rotated);
            self.trim();
            self.write_list();
        }
        let mut file = sys::File::open_append(&current)?;
        self.size = file.size().unwrap_or(0);
        self.day = time::day(now);
        self.file = Some(file);
        Ok(())
    }

    fn trim(&mut self) {
        while self.old_paths.len() > self.config.max_file_num {
            if let Some(path) = self.old_paths.pop_front() {
                _ = sys::remove_file(&path);
            }
        }
    }

    fn write_list(&mut self) {
        let path = self.list_path();
        let Ok(mut file) = sys::File::open_truncate(&path) else {
            return;
        };
        for old in &self.old_paths {
            let line = old.to_string_lossy();
            if file.write_all(line.as_bytes()).is_err() || file.write_all(b"\n").is_err() {
                return;
            }
        }
    }

    /// Appends a fatal record to `<prefix>.fatal`, independent of rotation.
    pub(crate) fn write_fatal(&mut self, bytes: &[u8]) {
        let path = self.fatal_path();
        let Ok(mut file) = sys::File::open_append(&path) else {
            return;
        };
        _ = file.write_all(bytes);
        _ = file.flush();
    }

    /// Flushes the active file.
    pub(crate) fn flush(&mut self) {
        if let Some(file) = self.file.as_mut() {
            _ = file.flush();
        }
    }

    /// Path of the active log file (for diagnostics and tests).
    #[cfg(test)]
    pub(crate) fn active_path_for_test(&self) -> PathBuf {
        self.active_path()
    }
}

#[cfg(test)]
mod tests {
    use super::FileSink;
    use crate::common::log::config::LogConfig;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "open-coroutine-log-sink-{}-{nanos}",
            std::process::id()
        ))
    }

    fn config(dir: &Path) -> LogConfig {
        LogConfig {
            dir: dir.to_path_buf(),
            prefix: "unit".into(),
            max_file_size: 16,
            max_file_num: 2,
            ..LogConfig::default()
        }
    }

    #[test]
    fn appends_records_and_rotates_by_size() -> io::Result<()> {
        let dir = temp_dir();
        let mut sink = FileSink::new(config(&dir));
        sink.open()?;
        sink.write(b"0123456789\n");
        sink.write(b"abcdefghij\n");
        sink.write(b"abcdefghij\n");
        sink.flush();

        let active = sink.active_path_for_test();
        let mut rotated = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            let is_log = path
                .extension()
                .is_some_and(|extension| extension == std::ffi::OsStr::new("log"));
            if is_log && path != active {
                rotated.push(
                    path.file_name()
                        .expect("name")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        assert_eq!(rotated.len(), 1, "one rotated file expected: {rotated:?}");
        let active = std::fs::read_to_string(sink.active_path_for_test())?;
        assert!(active.contains("abcdefghij"));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn records_rotated_files_in_the_ledger() -> io::Result<()> {
        let dir = temp_dir();
        let mut sink = FileSink::new(config(&dir));
        sink.open()?;
        sink.write(b"0123456789\n");
        sink.write(b"abcdefghij\n");
        sink.flush();

        let rotated: Vec<String> = std::fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == std::ffi::OsStr::new("log"))
                    && entry.file_name().to_string_lossy().starts_with("unit_")
            })
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(rotated.len(), 1, "one rotation expected: {rotated:?}");

        let ledger = std::fs::read_to_string(dir.join("unit.log.list"))?;
        assert!(
            ledger.contains(&rotated[0]),
            "ledger {ledger:?} does not list {:?}",
            rotated[0]
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn trims_excess_rotated_files() -> io::Result<()> {
        let dir = temp_dir();
        let mut sink = FileSink::new(config(&dir));
        sink.open()?;
        for _ in 0..5 {
            sink.write(b"0123456789abcdef\n");
        }
        sink.flush();
        let count = std::fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .filter(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let is_log = entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == std::ffi::OsStr::new("log"));
                name.starts_with("unit_") && is_log
            })
            .count();
        assert!(count <= 2, "rotation list should be trimmed, got {count}");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
