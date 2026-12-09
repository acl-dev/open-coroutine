#![cfg(windows)]

// Manual probe (#[ignore]): verify synchronous-style ReadFile/WriteFile and
// SetFilePointerEx semantics on a FILE_FLAG_OVERLAPPED handle, since forcing
// the flag at CreateFileW is the planned takeover strategy.
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_ALWAYS, FILE_BEGIN, FILE_CURRENT, FILE_FLAG_OVERLAPPED, ReadFile, SetFilePointerEx,
    WriteFile,
};
use windows_sys::Win32::System::IO::OVERLAPPED;

unsafe fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[test]
#[ignore = "manual probe for FILE_FLAG_OVERLAPPED sync-IO semantics"]
fn probe_sync_io_on_overlapped_handle() {
    unsafe {
        let tmp = std::env::temp_dir().join("oc_overlapped_probe.tmp");
        let path_str = tmp.to_string_lossy().to_string();
        let path = wide(&path_str);
        let f = windows_sys::Win32::Storage::FileSystem::CreateFileW(
            path.as_ptr(),
            0xC0000000, // GENERIC_READ | GENERIC_WRITE
            0,
            std::ptr::null(),
            CREATE_ALWAYS,
            FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        );
        assert_ne!(f, INVALID_HANDLE_VALUE, "CreateFileW failed");

        // synchronous-style WriteFile with NULL overlapped
        let data = b"hello world";
        let mut written = 0u32;
        let ok = WriteFile(
            f,
            data.as_ptr().cast(),
            data.len() as u32,
            &raw mut written,
            std::ptr::null_mut(),
        );
        eprintln!(
            "WriteFile(NULL ov) -> ok={ok} written={written} err={}",
            GetLastError()
        );

        // query position via SetFilePointerEx(FILE_CURRENT)
        let mut pos = 0i64;
        let ok = SetFilePointerEx(f, 0, &raw mut pos, FILE_CURRENT);
        eprintln!(
            "SetFilePointerEx query -> ok={ok} pos={pos} err={}",
            GetLastError()
        );

        // seek back to 0
        let mut newpos = 0i64;
        let ok = SetFilePointerEx(f, 0, &raw mut newpos, FILE_BEGIN);
        eprintln!(
            "SetFilePointerEx seek0 -> ok={ok} newpos={newpos} err={}",
            GetLastError()
        );

        // synchronous-style ReadFile with NULL overlapped
        let mut buf = [0u8; 5];
        let mut got = 0u32;
        let ok = ReadFile(
            f,
            buf.as_mut_ptr().cast(),
            5,
            &raw mut got,
            std::ptr::null_mut(),
        );
        eprintln!(
            "ReadFile(NULL ov) -> ok={ok} got={got} buf={:?} err={}",
            std::str::from_utf8(&buf),
            GetLastError()
        );

        // read again — did position advance?
        let mut buf2 = [0u8; 6];
        let mut got2 = 0u32;
        let ok = ReadFile(
            f,
            buf2.as_mut_ptr().cast(),
            6,
            &raw mut got2,
            std::ptr::null_mut(),
        );
        eprintln!(
            "ReadFile#2(NULL ov) -> ok={ok} got={got2} buf={:?} err={}",
            std::str::from_utf8(&buf2),
            GetLastError()
        );

        // explicit-offset overlapped ReadFile
        let mut ov: OVERLAPPED = std::mem::zeroed();
        ov.Anonymous.Anonymous.Offset = 6;
        ov.Anonymous.Anonymous.OffsetHigh = 0;
        let mut buf3 = [0u8; 5];
        let mut got3 = 0u32;
        let ok = ReadFile(f, buf3.as_mut_ptr().cast(), 5, &raw mut got3, &raw mut ov);
        eprintln!(
            "ReadFile(explicit ov off=6) -> ok={ok} got={got3} buf={:?} err={}",
            std::str::from_utf8(&buf3),
            GetLastError()
        );

        // --- IOCP section: does a synchronously-completing overlapped
        // ReadFile/WriteFile still post a completion packet? ---
        use windows_sys::Win32::System::IO::{
            CreateIoCompletionPort, GetQueuedCompletionStatusEx, OVERLAPPED_ENTRY,
        };
        use windows_sys::Win32::System::WindowsProgramming::FILE_SKIP_SET_EVENT_ON_HANDLE;
        let iocp = CreateIoCompletionPort(INVALID_HANDLE_VALUE, std::ptr::null_mut(), 0, 0);
        assert!(!iocp.is_null());
        let bound = CreateIoCompletionPort(f, iocp, 0x1234, 0);
        assert!(!bound.is_null());
        assert_ne!(
            windows_sys::Win32::Storage::FileSystem::SetFileCompletionNotificationModes(
                f,
                u8::try_from(FILE_SKIP_SET_EVENT_ON_HANDLE).unwrap(),
            ),
            0
        );

        let mut wov: OVERLAPPED = std::mem::zeroed();
        let mut wn = 0u32;
        let ok = WriteFile(
            f,
            data.as_ptr().cast(),
            data.len() as u32,
            &raw mut wn,
            &raw mut wov,
        );
        eprintln!("WriteFile(ov) -> ok={ok} wn={wn} err={}", GetLastError());

        let mut rov: OVERLAPPED = std::mem::zeroed(); // offset 0
        let mut rbuf = [0u8; 5];
        let mut rn = 0u32;
        let ok = ReadFile(f, rbuf.as_mut_ptr().cast(), 5, &raw mut rn, &raw mut rov);
        eprintln!(
            "ReadFile(ov) -> ok={ok} rn={rn} buf={:?} err={} internal={:#x}",
            std::str::from_utf8(&rbuf),
            GetLastError(),
            rov.Internal
        );

        // drain whatever packets were posted (wait up to 2s total)
        let mut packets = 0;
        for _ in 0..10 {
            let mut entries: [OVERLAPPED_ENTRY; 8] = std::mem::zeroed();
            let mut got = 0u32;
            let ret =
                GetQueuedCompletionStatusEx(iocp, entries.as_mut_ptr(), 8, &raw mut got, 200, 0);
            if ret == 0 {
                eprintln!(
                    "GQCSEx drained after {packets} packets, err={}",
                    GetLastError()
                );
                break;
            }
            for e in &entries[..got as usize] {
                packets += 1;
                eprintln!(
                    "packet {packets}: bytes={} key={:#x} ov={:p}",
                    e.dwNumberOfBytesTransferred, e.lpCompletionKey, e.lpOverlapped
                );
                let ov = e.lpOverlapped.cast::<OVERLAPPED>();
                eprintln!(
                    "  ov.Internal={:#x} InternalHigh={:#x}",
                    (*ov).Internal,
                    (*ov).InternalHigh
                );
            }
        }

        CloseHandle(f);
        let _ = windows_sys::Win32::Foundation::CloseHandle(iocp);
        let _ = std::fs::remove_file(&tmp);
    }
}
