// `libc::syscall` interposition on Linux/Android: a syscall number with a
// dispatch entry routes through the regular chain exactly like its libc
// wrapper; every other number passes through to the real `syscall` with
// identical results.

#[open_coroutine::main]
pub fn main() {
    #[cfg(feature = "ci")]
    let _guard = open_coroutine_core::common::ci::Guard::init();
    syscall_test();
}

#[allow(warnings)]
#[cfg(any(target_os = "linux", target_os = "android"))]
fn syscall_test() {
    // Dispatch arm: `SYS_getpid` forwards to the `getpid` dispatch entry.
    let pid = unsafe { libc::syscall(libc::SYS_getpid) };
    assert_eq!(pid, unsafe { libc::getpid() } as _);

    // Passthrough: `SYS_getppid` has no dispatch entry and must reach the
    // real `syscall` untouched.
    let ppid = unsafe { libc::syscall(libc::SYS_getppid) };
    assert_eq!(ppid, unsafe { libc::getppid() } as _);

    // Dispatch arm with pointer arguments.
    let req = libc::timespec {
        tv_sec: 0,
        tv_nsec: 1_000_000,
    };
    let r = unsafe {
        libc::syscall(
            libc::SYS_nanosleep,
            &raw const req,
            std::ptr::null_mut::<libc::timespec>(),
        )
    };
    assert_eq!(r, 0);

    // Error semantics: the raw syscall ABI returns `-errno`, not `-1`.
    let bad = unsafe { libc::syscall(libc::SYS_read, -1, std::ptr::null_mut::<libc::c_void>(), 0) };
    assert_eq!(bad, -libc::c_long::from(libc::EBADF));

    // Dispatch arms inside a coroutine: the routed entries see a live
    // coroutine context, and `SYS_gettid` must return this thread's tid.
    // The handle is joined so a panic inside the task fails the test
    // instead of being silently dropped.
    let handle = open_coroutine::task!(
        |_| {
            let tid = unsafe { libc::syscall(libc::SYS_gettid) };
            assert!(tid > 0);
            assert_eq!(tid, unsafe { libc::syscall(libc::SYS_gettid) });

            // `SYS_write`/`SYS_read` on a pipe exercise the fd-based
            // dispatch entries inside coroutine context.
            let mut fds: [libc::c_int; 2] = [0; 2];
            assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
            let msg = b"syscall-router";
            let written =
                unsafe { libc::syscall(libc::SYS_write, fds[1], msg.as_ptr(), msg.len()) };
            assert_eq!(written, msg.len() as libc::c_long);

            // `ppoll` dispatch arm via the libc wrapper: the buffered pipe
            // byte makes the read end ready immediately. Runs before the
            // `read` below drains the pipe.
            let mut pfd = libc::pollfd {
                fd: fds[0],
                events: libc::POLLIN,
                revents: 0,
            };
            let zero = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            let n = unsafe { libc::ppoll(&raw mut pfd, 1, &raw const zero, std::ptr::null()) };
            assert_eq!(n, 1);
            assert_eq!(pfd.revents & libc::POLLIN, libc::POLLIN);

            // The `SYS_ppoll` arm routes the same call through `syscall()`;
            // the kernel's trailing `sigsetsize` slot is never read.
            pfd.revents = 0;
            let n = unsafe {
                libc::syscall(
                    libc::SYS_ppoll,
                    &raw mut pfd,
                    1,
                    &raw const zero,
                    std::ptr::null::<libc::sigset_t>(),
                    std::mem::size_of::<libc::sigset_t>() as libc::c_long,
                )
            };
            assert_eq!(n, 1);
            assert_eq!(pfd.revents & libc::POLLIN, libc::POLLIN);

            // `pselect` with no fd sets and a 20ms timeout exercises the
            // Nio wait loop: the coroutine suspends on `EventLoops` until
            // the budget expires and the call returns 0.
            let twenty_ms = libc::timespec {
                tv_sec: 0,
                tv_nsec: 20_000_000,
            };
            let n = unsafe {
                libc::pselect(
                    0,
                    std::ptr::null_mut::<libc::fd_set>(),
                    std::ptr::null_mut::<libc::fd_set>(),
                    std::ptr::null_mut::<libc::fd_set>(),
                    &raw const twenty_ms,
                    std::ptr::null(),
                )
            };
            assert_eq!(n, 0);

            // `SYS_pselect6`'s sixth argument is a `sigset_argpack`
            // (`{ sigset_t *p; size_t size }`); a null mask pointer keeps
            // the signal mask unchanged.
            #[repr(C)]
            struct SigsetArgpack {
                p: *const libc::sigset_t,
                size: usize,
            }
            let pack = SigsetArgpack {
                p: std::ptr::null(),
                size: 0,
            };
            let n = unsafe {
                libc::syscall(
                    libc::SYS_pselect6,
                    0,
                    std::ptr::null_mut::<libc::fd_set>(),
                    std::ptr::null_mut::<libc::fd_set>(),
                    std::ptr::null_mut::<libc::fd_set>(),
                    &raw const twenty_ms,
                    &raw const pack,
                )
            };
            assert_eq!(n, 0);

            let mut buf = [0u8; 32];
            let read =
                unsafe { libc::syscall(libc::SYS_read, fds[0], buf.as_mut_ptr(), buf.len()) };
            assert_eq!(read, msg.len() as libc::c_long);
            assert_eq!(&buf[..msg.len()], msg);
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
            }
        },
        (),
    );
    assert!(handle.join().expect("coroutine task panicked").is_some());
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn syscall_test() {}
