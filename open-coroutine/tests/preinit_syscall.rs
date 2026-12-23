//! Regression test: hooked syscalls issued before `open_coroutine::init`
//! must reach the real entry points. The hook library is a load-time
//! dependency, so detours are live before `EventLoops` exists; bypassed
//! calls that reached the NIO/IOCP layers called `EventLoops::wait_event`
//! and panicked with "EventLoops not init !" inside an `extern "system"`
//! frame, aborting the whole process. This test intentionally performs no
//! init and lives in its own binary so no other test can initialize first.

#[test]
fn pre_init_hooked_syscalls_fall_through() {
    // Reference (but never call) `init` so the linker keeps the
    // `open_coroutine_hook` dylib — ld64 dead-strips dylibs whose symbols
    // are unreferenced, which would leave the hooks uninstalled.
    std::hint::black_box(open_coroutine::init as fn(open_coroutine::Config));
    #[cfg(unix)]
    unsafe {
        // Leaf sleep impls have no Raw layer of their own; bypassed calls
        // must invoke the real entry point directly.
        let ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 1_000_000,
        };
        assert_eq!(libc::nanosleep(&ts, std::ptr::null_mut()), 0);
        // NIO poll emulation sleeps through `EventLoops::wait_event`;
        // nfds=0 with a 1ms timeout always reaches it.
        assert_eq!(libc::poll(std::ptr::null_mut(), 0, 1), 0);
    }
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Threading::Sleep(1);
    }
}
