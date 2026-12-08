//! Manual probe (ignored by default): what does `syscall::connect` return
//! across same-socket retries after a timeout?
//!
//! Windows: `cargo test -p open-coroutine-core --features ci --test connect_retry -- --ignored --nocapture`
//! Unix (needs a blackhole route, e.g. iptables DROP + low tcp_syn_retries):
//! `cargo test -p open-coroutine-core --features ci --test connect_retry -- --ignored --nocapture`

// `syscall::connect` only exists with the `syscall` feature; CI's
// `--no-default-features --features iocp,ci` row compiles this file too.
#![cfg(feature = "syscall")]

#[cfg(unix)]
mod unix_probe {
    use open_coroutine_core::config::Config;
    use open_coroutine_core::net::EventLoops;
    use open_coroutine_core::syscall::connect;
    use std::os::fd::RawFd;
    use std::thread::sleep;
    use std::time::Duration;

    #[test]
    #[ignore = "manual probe: needs a route that drops SYNs"]
    fn connect_retry_probe() {
        EventLoops::init(&Config::single());
        unsafe {
            let s: RawFd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, libc::IPPROTO_TCP);
            assert!(s >= 0, "socket failed");
            let mut addr: libc::sockaddr_in = std::mem::zeroed();
            addr.sin_family = libc::AF_INET as _;
            addr.sin_port = 80u16.to_be();
            // 192.0.2.123 — dropped by iptables OUTPUT rule.
            addr.sin_addr = libc::in_addr {
                s_addr: u32::from_be_bytes([192, 0, 2, 123]),
            };
            for i in 0..3 {
                let start = std::time::Instant::now();
                let r = connect(
                    s,
                    (&raw const addr).cast::<libc::sockaddr>(),
                    size_of::<libc::sockaddr_in>() as u32,
                );
                let e = std::io::Error::last_os_error().raw_os_error();
                println!(
                    "attempt {i}: r={r} errno={e:?} elapsed={:?}",
                    start.elapsed()
                );
                if r == 0 {
                    break;
                }
                sleep(Duration::from_millis(300));
            }
            libc::close(s);
            _ = EventLoops::stop(Duration::from_secs(5));
        }
    }
}

#[cfg(windows)]
mod windows_probe {
    use open_coroutine_core::config::Config;
    use open_coroutine_core::net::EventLoops;
    use open_coroutine_core::syscall::connect;
    use std::ffi::c_int;
    use std::thread::sleep;
    use std::time::Duration;
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, IPPROTO_TCP, SO_SNDTIMEO, SOCK_STREAM, SOCKADDR, SOCKADDR_IN, SOL_SOCKET, WSADATA,
        WSAStartup, closesocket, setsockopt, socket,
    };

    #[test]
    #[ignore = "manual probe: needs a route that drops SYNs"]
    fn connect_retry_probe() {
        EventLoops::init(&Config::single());
        unsafe {
            let mut wsa: WSADATA = std::mem::zeroed();
            assert_eq!(WSAStartup(0x0202, &raw mut wsa), 0, "WSAStartup failed");
            for (target, port) in [
                ([192, 0, 2, 1], 25u16),
                ([192, 0, 2, 1], 81),
                ([192, 0, 2, 1], 8080),
                ([10, 255, 255, 1], 81),
                ([198, 51, 100, 1], 81),
            ] {
                let s = socket(AF_INET.into(), SOCK_STREAM, IPPROTO_TCP);
                assert_ne!(s, usize::MAX, "socket failed");
                let tv: i32 = 2000;
                _ = setsockopt(
                    s,
                    SOL_SOCKET,
                    SO_SNDTIMEO,
                    (&raw const tv).cast::<u8>(),
                    size_of::<i32>() as c_int,
                );
                let mut addr: SOCKADDR_IN = std::mem::zeroed();
                addr.sin_family = AF_INET as u16;
                addr.sin_port = u16::to_be(port);
                addr.sin_addr.S_un.S_addr = u32::from_be_bytes(target);
                println!("=== target {target:?}:{port} ===");
                for i in 0..3 {
                    let start = std::time::Instant::now();
                    let r = connect(
                        s,
                        (&raw const addr).cast::<SOCKADDR>(),
                        size_of::<SOCKADDR_IN>() as c_int,
                    );
                    let e = std::io::Error::last_os_error().raw_os_error();
                    println!(
                        "attempt {i}: r={r} errno={e:?} elapsed={:?}",
                        start.elapsed()
                    );
                    if r == 0 {
                        break;
                    }
                    sleep(Duration::from_millis(300));
                }
                _ = closesocket(s);
            }
            _ = EventLoops::stop(Duration::from_secs(5));
        }
    }
}
