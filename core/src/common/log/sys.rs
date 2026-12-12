//! File and stderr primitives used by the logger.
//!
//! Everything here reaches the kernel through the original entry points in
//! [`crate::common::constants`]. `std::fs` is deliberately avoided: its
//! `write`/`rename`/`unlink`/`mkdir` calls resolve to the hooked symbols after
//! the framework starts, and would re-enter syscall dispatch from the log
//! writer thread.

#[cfg(unix)]
mod imp {
    use crate::common::constants;
    use libc::{c_int, mode_t};
    use std::ffi::CString;
    use std::io;
    use std::os::fd::RawFd;
    use std::path::Path;

    /// An owned file descriptor.
    #[derive(Debug)]
    pub(crate) struct File {
        fd: RawFd,
    }

    fn cpath(path: &Path) -> io::Result<CString> {
        CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))
    }

    fn open(path: &Path, flags: c_int) -> io::Result<File> {
        let path = cpath(path)?;
        let fd =
            unsafe { (*constants::unix::openat)(libc::AT_FDCWD, path.as_ptr(), flags, 0o644_u32) };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(File { fd })
        }
    }

    impl File {
        pub(crate) fn open_append(path: &Path) -> io::Result<Self> {
            open(
                path,
                libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND | libc::O_CLOEXEC,
            )
        }

        pub(crate) fn open_truncate(path: &Path) -> io::Result<Self> {
            open(
                path,
                libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC,
            )
        }

        pub(crate) fn open_read(path: &Path) -> io::Result<Self> {
            open(path, libc::O_RDONLY | libc::O_CLOEXEC)
        }

        pub(crate) fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
            write_all_fd(self.fd, buf)
        }

        pub(crate) fn read_to_end(&mut self) -> io::Result<Vec<u8>> {
            const MAX_READ: usize = 4 << 20;
            let mut out = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let read = unsafe {
                    (*constants::unix::read)(self.fd, chunk.as_mut_ptr().cast(), chunk.len())
                };
                if read < 0 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() == Some(libc::EINTR) {
                        continue;
                    }
                    return Err(error);
                }
                if read == 0 {
                    return Ok(out);
                }
                let read =
                    usize::try_from(read).map_err(|_| io::Error::other("negative read result"))?;
                out.extend_from_slice(&chunk[..read]);
                if out.len() >= MAX_READ {
                    return Ok(out);
                }
            }
        }

        pub(crate) fn size(&mut self) -> io::Result<u64> {
            let size = unsafe { (*constants::unix::lseek)(self.fd, 0, libc::SEEK_END) };
            if size < 0 {
                Err(io::Error::last_os_error())
            } else {
                u64::try_from(size).map_err(|_| io::Error::other("negative file size"))
            }
        }

        pub(crate) fn flush(&mut self) -> io::Result<()> {
            if unsafe { (*constants::unix::fsync)(self.fd) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            _ = unsafe { (*constants::unix::close)(self.fd) };
        }
    }

    pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
        let from = cpath(from)?;
        let to = cpath(to)?;
        let result = unsafe {
            (*constants::unix::renameat)(libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr())
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub(crate) fn remove_file(path: &Path) -> io::Result<()> {
        let path = cpath(path)?;
        if unsafe { (*constants::unix::unlink)(path.as_ptr()) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn create_dir(path: &Path) -> io::Result<()> {
        let path = cpath(path)?;
        let mode: mode_t = 0o755;
        if unsafe { (*constants::unix::mkdir)(path.as_ptr(), mode) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Writes `buf` to `fd` through the original `write`, retrying on `EINTR`.
    ///
    /// Async-signal-safe once [`constants::unix::write`] has been resolved.
    pub(crate) fn write_all_fd(fd: RawFd, buf: &[u8]) -> io::Result<()> {
        let mut buf = buf;
        while !buf.is_empty() {
            let written = unsafe { (*constants::unix::write)(fd, buf.as_ptr().cast(), buf.len()) };
            if written < 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(error);
            }
            let written =
                usize::try_from(written).map_err(|_| io::Error::other("negative write result"))?;
            buf = &buf[written..];
        }
        Ok(())
    }

    pub(crate) fn write_stderr(buf: &[u8]) {
        let mut buf = buf;
        while !buf.is_empty() {
            let written = unsafe {
                (*constants::unix::write)(libc::STDERR_FILENO, buf.as_ptr().cast(), buf.len())
            };
            if written <= 0 {
                return;
            }
            match usize::try_from(written) {
                Ok(written) => buf = &buf[written..],
                Err(_) => return,
            }
        }
    }

    pub(crate) fn create_dir_all(path: &Path) -> io::Result<()> {
        if path.as_os_str().is_empty() {
            return Ok(());
        }
        if path.is_dir() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            create_dir_all(parent)?;
        }
        match create_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.raw_os_error() == Some(libc::EEXIST) && path.is_dir() => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(windows)]
mod imp {
    use crate::common::constants;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{
        ERROR_ALREADY_EXISTS, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateDirectoryW, DeleteFileW, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL, FILE_END,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FlushFileBuffers,
        MOVEFILE_REPLACE_EXISTING, MoveFileExW, OPEN_ALWAYS,
    };
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};

    /// An owned file handle.
    #[derive(Debug)]
    pub(crate) struct File {
        handle: HANDLE,
    }

    // The handle is only touched by the thread that owns `File`; the logger
    // shares it through a mutex.
    unsafe impl Send for File {}
    unsafe impl Sync for File {}

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    fn open(path: &Path, access: u32, disposition: u32) -> io::Result<File> {
        let path = wide(path);
        let handle = unsafe {
            (*constants::windows::CreateFileW)(
                path.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                disposition,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(File { handle })
        }
    }

    impl File {
        pub(crate) fn open_append(path: &Path) -> io::Result<Self> {
            open(path, FILE_APPEND_DATA, OPEN_ALWAYS)
        }

        pub(crate) fn open_truncate(path: &Path) -> io::Result<Self> {
            open(
                path,
                GENERIC_WRITE,
                windows_sys::Win32::Storage::FileSystem::CREATE_ALWAYS,
            )
        }

        pub(crate) fn open_read(path: &Path) -> io::Result<Self> {
            open(
                path,
                GENERIC_READ,
                windows_sys::Win32::Storage::FileSystem::OPEN_EXISTING,
            )
        }

        pub(crate) fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
            let mut offset = 0;
            while offset < buf.len() {
                let chunk = &buf[offset..];
                let len = u32::try_from(chunk.len()).unwrap_or(u32::MAX);
                let mut written = 0_u32;
                let ok = unsafe {
                    (*constants::windows::WriteFile)(
                        self.handle,
                        chunk.as_ptr(),
                        len,
                        &raw mut written,
                        std::ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                if written == 0 {
                    return Err(io::Error::other("WriteFile wrote zero bytes"));
                }
                offset += usize::try_from(written)
                    .map_err(|_| io::Error::other("invalid written length"))?;
            }
            Ok(())
        }

        pub(crate) fn read_to_end(&mut self) -> io::Result<Vec<u8>> {
            const MAX_READ: usize = 4 << 20;
            let mut out = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let mut read = 0_u32;
                let ok = unsafe {
                    (*constants::windows::ReadFile)(
                        self.handle,
                        chunk.as_mut_ptr(),
                        u32::try_from(chunk.len()).expect("chunk fits u32"),
                        &raw mut read,
                        std::ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    let error = io::Error::last_os_error();
                    // EOF on a synchronous read is reported as success with
                    // zero bytes, but keep the error path for pipes.
                    if error.raw_os_error()
                        == Some(windows_sys::Win32::Foundation::ERROR_HANDLE_EOF.cast_signed())
                    {
                        return Ok(out);
                    }
                    return Err(error);
                }
                if read == 0 {
                    return Ok(out);
                }
                let read =
                    usize::try_from(read).map_err(|_| io::Error::other("invalid read length"))?;
                out.extend_from_slice(&chunk[..read]);
                if out.len() >= MAX_READ {
                    return Ok(out);
                }
            }
        }

        pub(crate) fn size(&mut self) -> io::Result<u64> {
            let mut position = 0_i64;
            let ok = unsafe {
                (*constants::windows::SetFilePointerEx)(self.handle, 0, &raw mut position, FILE_END)
            };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                u64::try_from(position).map_err(|_| io::Error::other("negative file size"))
            }
        }

        pub(crate) fn flush(&mut self) -> io::Result<()> {
            if unsafe { FlushFileBuffers(self.handle) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            _ = unsafe { (*constants::windows::CloseHandle)(self.handle) };
        }
    }

    pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
        let from = wide(from);
        let to = wide(to);
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub(crate) fn remove_file(path: &Path) -> io::Result<()> {
        let path = wide(path);
        if unsafe { DeleteFileW(path.as_ptr()) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn create_dir(path: &Path) -> io::Result<()> {
        let path = wide(path);
        if unsafe { CreateDirectoryW(path.as_ptr(), std::ptr::null()) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub(crate) fn create_dir_all(path: &Path) -> io::Result<()> {
        if path.as_os_str().is_empty() {
            return Ok(());
        }
        if path.is_dir() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            create_dir_all(parent)?;
        }
        match create_dir(path) {
            Ok(()) => Ok(()),
            Err(error)
                if error.raw_os_error() == Some(ERROR_ALREADY_EXISTS.cast_signed())
                    && path.is_dir() =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn write_stderr(buf: &[u8]) {
        let handle = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return;
        }
        let mut offset = 0;
        while offset < buf.len() {
            let chunk = &buf[offset..];
            let len = u32::try_from(chunk.len()).unwrap_or(u32::MAX);
            let mut written = 0_u32;
            let ok = unsafe {
                (*constants::windows::WriteFile)(
                    handle,
                    chunk.as_ptr(),
                    len,
                    &raw mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                return;
            }
            match usize::try_from(written) {
                Ok(written) => offset += written,
                Err(_) => return,
            }
        }
    }
}

pub(crate) use imp::{File, create_dir_all, remove_file, rename, write_stderr};

#[cfg(unix)]
pub(crate) use imp::write_all_fd;

#[cfg(test)]
mod tests {
    use super::File;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "open-coroutine-log-sys-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn writes_reads_and_sizes_a_file() -> std::io::Result<()> {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("a.log");
        {
            let mut file = File::open_append(&path)?;
            file.write_all(b"hello ")?;
            file.write_all(b"world")?;
            assert_eq!(file.size()?, 11);
            file.flush()?;
        }
        let mut file = File::open_read(&path)?;
        assert_eq!(file.read_to_end()?, b"hello world");
        drop(file);
        super::remove_file(&path)?;
        std::fs::remove_dir(&dir)?;
        Ok(())
    }

    #[test]
    fn creates_nested_directories() -> std::io::Result<()> {
        let dir = temp_dir().join("a").join("b");
        super::create_dir_all(&dir)?;
        assert!(dir.is_dir());
        std::fs::remove_dir_all(dir.parent().expect("parent").parent().expect("root"))?;
        Ok(())
    }
}
