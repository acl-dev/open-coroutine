//! Probe: `FileExt::read_at`/`write_at` on Linux resolve to the `pread64`/
//! `pwrite64` libc symbols (verified via `nm -D` on the test binaries), which
//! previously bypassed OC's syscall dispatch entirely. Inside a coroutine on
//! the io_uring backend they must go through IORING_OP_READ/WRITE with an
//! explicit offset.

#![cfg(all(unix, target_os = "linux"))]

use open_coroutine::{JoinHandle, task};
use std::fs::OpenOptions;
use std::io::{Error, Result};
use std::os::unix::fs::FileExt;
use std::time::Duration;

#[open_coroutine::main(event_loop_size = 1, max_size = 1)]
pub fn main() -> Result<()> {
    let join_handle: JoinHandle<Result<()>> = task!(
        |_| {
            let path = "/tmp/oc_pread_write_at_probe.bin";
            let f = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)?;
            f.write_all_at(b"XXXX", 8)?;
            f.write_all_at(b"YYYY", 0)?;
            let mut buf = [0u8; 12];
            let n = f.read_at(&mut buf, 0)?;
            assert_eq!(&buf[..n], b"YYYY\0\0\0\0XXXX");
            let mut buf2 = [0u8; 4];
            let n2 = f.read_at(&mut buf2, 8)?;
            assert_eq!(&buf2[..n2], b"XXXX");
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
fn pread_write_at_probe() -> Result<()> {
    main()
}
