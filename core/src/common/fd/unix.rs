use super::SystemFd;
use std::ffi::c_int;

pub(super) fn set_non_blocking_flag(fd: SystemFd, on: bool) -> bool {
    let fd = fd.raw();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return false;
    }
    unsafe {
        libc::fcntl(
            fd,
            libc::F_SETFL,
            if on {
                flags | libc::O_NONBLOCK
            } else {
                flags & !libc::O_NONBLOCK
            },
        ) == 0
    }
}

pub(super) fn is_non_blocking(fd: SystemFd) -> bool {
    let flags = unsafe { libc::fcntl(fd.raw(), libc::F_GETFL) };
    if flags < 0 {
        return false;
    }
    (flags & libc::O_NONBLOCK) != 0
}

/// Check if the file descriptor refers to a socket.
/// Non-socket fds (regular files, pipes, etc.) don't support epoll-based
/// event notification and should bypass the NIO (non-blocking I/O + event loop) path.
pub(super) fn is_socket(fd: SystemFd) -> bool {
    unsafe {
        let mut stat: libc::stat = std::mem::zeroed();
        libc::fstat(fd.raw(), &raw mut stat) == 0 && (stat.st_mode & libc::S_IFMT) == libc::S_IFSOCK
    }
}

fn query_time_limit(fd: SystemFd, option: c_int) -> Option<u64> {
    unsafe {
        let mut tv: libc::timeval = std::mem::zeroed();
        let mut len = libc::socklen_t::try_from(size_of::<libc::timeval>()).expect("overflow");
        if libc::getsockopt(
            fd.raw(),
            libc::SOL_SOCKET,
            option,
            std::ptr::from_mut(&mut tv).cast(),
            &raw mut len,
        ) == -1
        {
            let error = std::io::Error::last_os_error();
            if Some(libc::ENOTSOCK) == error.raw_os_error() {
                // not a socket
                return None;
            }
            panic!("getsockopt failed: {error}");
        }
        Some(get_time_limit(&tv))
    }
}

pub(super) fn query_send_time_limit(fd: SystemFd) -> Option<u64> {
    query_time_limit(fd, libc::SO_SNDTIMEO)
}

pub(super) fn query_recv_time_limit(fd: SystemFd) -> Option<u64> {
    query_time_limit(fd, libc::SO_RCVTIMEO)
}

pub(crate) fn get_time_limit(tv: &libc::timeval) -> u64 {
    let mut time_limit = u64::try_from(tv.tv_sec)
        .expect("overflow")
        .saturating_mul(1_000_000_000)
        .saturating_add(
            u64::try_from(tv.tv_usec)
                .expect("overflow")
                .saturating_mul(1_000),
        );
    if 0 == time_limit {
        // 取消超时
        time_limit = u64::MAX;
    }
    time_limit
}
