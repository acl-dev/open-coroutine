#![cfg(all(windows, feature = "iocp"))]

// NOTE: modern Rust std performs file I/O through ntdll
// (`NtReadFile`/`NtWriteFile`/`NtCreateFile`), bypassing the kernel32
// `ReadFile`/`WriteFile`/`CreateFileW` entry points this hook covers.
// These tests therefore call the Win32 APIs directly, which is the surface
// the IOCP data plane actually intercepts.

use open_coroutine::{Config, JoinHandle, init, shutdown, task};
use std::io::Result;
use std::sync::Once;
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, GetLastError, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_ALWAYS, FILE_BEGIN, FILE_CURRENT, ReadFile, SetFilePointerEx, WriteFile,
};
use windows_sys::Win32::System::IO::OVERLAPPED;

static INIT: Once = Once::new();

fn ensure_init() {
    INIT.call_once(|| init(Config::single()));
}

const HELLO: &[u8] = b"Hello World!";

unsafe fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_tmp(name: &str) -> windows_sys::Win32::Foundation::HANDLE {
    let tmp = std::env::temp_dir().join(name);
    let path = unsafe { wide(&tmp.to_string_lossy()) };
    unsafe {
        let file = windows_sys::Win32::Storage::FileSystem::CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            std::ptr::null(),
            CREATE_ALWAYS,
            0,
            std::ptr::null_mut(),
        );
        assert_ne!(file, INVALID_HANDLE_VALUE, "CreateFileW failed");
        file
    }
}

fn file_io_roundtrip(name: &str) -> Result<()> {
    let tmp = std::env::temp_dir().join(name);
    let file = open_tmp(name);
    unsafe {
        let mut written = 0u32;
        let ok = WriteFile(
            file,
            HELLO.as_ptr(),
            HELLO.len() as u32,
            &raw mut written,
            std::ptr::null_mut(),
        );
        assert_eq!(ok, 1, "WriteFile failed: {}", GetLastError());
        assert_eq!(written as usize, HELLO.len());

        // Position must have advanced to the end of the write.
        let mut pos = 0i64;
        assert_ne!(
            SetFilePointerEx(file, 0, &raw mut pos, FILE_CURRENT),
            0,
            "tell failed"
        );
        assert_eq!(pos, i64::try_from(HELLO.len()).expect("len"));

        let mut start = 0i64;
        assert_ne!(
            SetFilePointerEx(file, 0, &raw mut start, FILE_BEGIN),
            0,
            "seek failed"
        );

        let mut buf = [0u8; 64];
        let mut got = 0u32;
        let ok = ReadFile(
            file,
            buf.as_mut_ptr(),
            5,
            &raw mut got,
            std::ptr::null_mut(),
        );
        assert_eq!(ok, 1, "ReadFile failed: {}", GetLastError());
        assert_eq!(got, 5);
        assert_eq!(&buf[..5], &HELLO[..5]);

        // Second read observes the advanced position.
        let ok = ReadFile(
            file,
            buf.as_mut_ptr(),
            6,
            &raw mut got,
            std::ptr::null_mut(),
        );
        assert_eq!(ok, 1, "ReadFile#2 failed: {}", GetLastError());
        assert_eq!(got, 6);
        assert_eq!(&buf[..6], &HELLO[5..11]);

        // One byte remains before EOF.
        let ok = ReadFile(
            file,
            buf.as_mut_ptr(),
            8,
            &raw mut got,
            std::ptr::null_mut(),
        );
        assert_eq!(ok, 1, "ReadFile#3 failed: {}", GetLastError());
        assert_eq!(got, 1);
        assert_eq!(buf[0], HELLO[11]);

        // EOF reports success with zero bytes.
        let ok = ReadFile(
            file,
            buf.as_mut_ptr(),
            8,
            &raw mut got,
            std::ptr::null_mut(),
        );
        assert_eq!(ok, 1, "ReadFile#4 failed: {}", GetLastError());
        assert_eq!(got, 0);

        CloseHandle(file);
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

// An explicit caller-managed OVERLAPPED must pass through untouched: the
// real API owns the completion, not the IOCP data plane.
fn caller_overlapped_roundtrip(name: &str) -> Result<()> {
    let tmp = std::env::temp_dir().join(name);
    let file = open_tmp(name);
    unsafe {
        let mut ov: OVERLAPPED = std::mem::zeroed();
        let mut written = 0u32;
        let ok = WriteFile(
            file,
            HELLO.as_ptr(),
            HELLO.len() as u32,
            &raw mut written,
            &raw mut ov,
        );
        // May complete inline (TRUE) or asynchronously (FALSE +
        // ERROR_IO_PENDING); the caller-owned overlapped is responsible for
        // the result either way.
        if ok == 0 {
            assert_eq!(GetLastError(), 997, "unexpected WriteFile error");
        } else {
            assert_eq!(written as usize, HELLO.len());
        }
        CloseHandle(file);
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

// Synchronous-style file I/O inside a coroutine is submitted to the IOCP
// data plane: the coroutine suspends and resumes on completion. The same
// calls on a plain thread preserve synchronous semantics, and a
// caller-managed OVERLAPPED bypasses the data plane entirely.
#[test]
fn file_io_iocp() -> Result<()> {
    ensure_init();
    let join_handle: JoinHandle<Result<()>> =
        task!(|_| file_io_roundtrip("oc_file_iocp_co.tmp"), ());
    let result = match join_handle.timeout_join(Duration::from_secs(30))? {
        Some(r) => r,
        None => Err(std::io::Error::other("file io task timed out")),
    };
    result?;
    file_io_roundtrip("oc_file_iocp_thread.tmp")?;
    caller_overlapped_roundtrip("oc_file_iocp_caller_ov.tmp")?;
    shutdown();
    Ok(())
}
