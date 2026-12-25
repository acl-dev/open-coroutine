use open_coroutine::{JoinHandle, task};
use open_coroutine_core::common::now;
use std::time::Duration;

const TIMEOUT_USEC: i32 = 20_000; // 20ms

#[open_coroutine::main(event_loop_size = 1, max_size = 1)]
pub fn main() {
    #[cfg(feature = "ci")]
    let _guard = open_coroutine_core::common::ci::Guard::init();
    let join_handle: JoinHandle<u64> = task!(
        move |_| {
            let start = now();
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::Networking::WinSock::{
                    AF_INET, FD_SET, INVALID_SOCKET, SOCK_DGRAM, SOCKET, TIMEVAL, WSAStartup,
                };
                // select requires WSAStartup; socket() also exercises the
                // hooked path so the fd is valid for FD_SET.
                let mut wsa_data = std::mem::zeroed();
                _ = WSAStartup(0x0202, &raw mut wsa_data);
                let socket: SOCKET =
                    windows_sys::Win32::Networking::WinSock::socket(AF_INET as i32, SOCK_DGRAM, 0);
                assert_ne!(socket, INVALID_SOCKET, "socket() failed");
                let mut readfds: FD_SET = std::mem::zeroed();
                readfds.fd_array[0] = socket;
                readfds.fd_count = 1;
                let timeout = TIMEVAL {
                    tv_sec: 0,
                    tv_usec: TIMEOUT_USEC,
                };
                windows_sys::Win32::Networking::WinSock::select(
                    (socket + 1) as i32,
                    &raw mut readfds,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &raw const timeout as *mut _,
                );
                windows_sys::Win32::Networking::WinSock::closesocket(socket);
            }
            #[cfg(unix)]
            unsafe {
                // nfds=0 with all-NULL fd_sets is legal: select just waits
                // out the timeout, which is exactly the path under test.
                let mut timeout = libc::timeval {
                    tv_sec: 0,
                    tv_usec: TIMEOUT_USEC as libc::suseconds_t,
                };
                libc::select(
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &raw mut timeout,
                );
            }
            now().saturating_sub(start) / 1_000_000
        },
        (),
    );
    let Some(elapsed_ms) = join_handle.timeout_join(Duration::from_secs(30)).unwrap() else {
        panic!("select_co task did not finish");
    };
    println!("[select_co] elapsed: {elapsed_ms}ms");
    // The NioSelectSyscall timeout bug inflated TIMEVAL microseconds into
    // milliseconds, making a 20ms timeout take ~20s.
    assert!(
        elapsed_ms < 5_000,
        "select timeout inflated: {elapsed_ms}ms for 20ms timeout"
    );
}
