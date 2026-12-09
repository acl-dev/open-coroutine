//! Regression test: sequential `write()` calls on a regular file must append
//! at the current file position. The io_uring operator used to submit
//! IORING_OP_WRITE with offset 0 (absolute), so every write overwrote the
//! start of the file.
//!
//! Unix only: relies on `FileExt::read_at` for offset-explicit inspection.

#![cfg(unix)]

use open_coroutine::{JoinHandle, task};
use std::fs::OpenOptions;
use std::io::{Error, Result, Write};
use std::os::unix::fs::FileExt;
use std::time::Duration;

#[open_coroutine::main(event_loop_size = 1, max_size = 1)]
pub fn main() -> Result<()> {
    let join_handle: JoinHandle<Result<()>> = task!(
        |_| {
            let path = "/tmp/oc_file_offset_probe.bin";
            let mut f = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)?;
            f.write_all(b"AAA")?;
            f.write_all(b"BBB")?;
            let mut buf = [0u8; 8];
            let n = f.read_at(&mut buf, 0)?;
            assert_eq!(&buf[..n], b"AAABBB");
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
fn file_offset_probe() -> Result<()> {
    main()
}
