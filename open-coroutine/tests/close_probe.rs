//! Probe: `close(2)` is hooked on unix so coroutine-side closes go through
//! the dispatch chain (io_uring `IORING_OP_CLOSE` when available, NIO/raw
//! otherwise). Verifies the fd is really closed afterwards and that closing
//! inside a coroutine does not hang or corrupt state.

#![cfg(unix)]

use open_coroutine::{JoinHandle, task};
use std::fs::{File, OpenOptions};
use std::io::{Error, Result};
use std::os::unix::io::{AsRawFd, IntoRawFd};
use std::time::Duration;

#[open_coroutine::main(event_loop_size = 1, max_size = 1)]
pub fn main() -> Result<()> {
    let join_handle: JoinHandle<Result<()>> = task!(
        |_| {
            let path = "/tmp/oc_close_probe.bin";
            // Path 1: File::drop -> close()
            let fd = {
                let f = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(path)?;
                let fd = f.as_raw_fd();
                fd
            };
            assert_eq!(unsafe { libc::fcntl(fd, libc::F_GETFD) }, -1);
            assert_eq!(Error::last_os_error().raw_os_error(), Some(libc::EBADF));

            // Path 2: explicit libc::close on a raw fd
            let f = File::open(path)?;
            let fd = f.into_raw_fd();
            assert_eq!(unsafe { libc::close(fd) }, 0);
            assert_eq!(unsafe { libc::fcntl(fd, libc::F_GETFD) }, -1);
            assert_eq!(Error::last_os_error().raw_os_error(), Some(libc::EBADF));
            Ok(())
        },
        ()
    );
    if let Some(r) = join_handle.timeout_join(Duration::from_secs(10))? {
        return r;
    }
    Err(Error::other("join timeout"))
}

#[test]
fn close_probe() -> Result<()> {
    main()
}
