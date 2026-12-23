use std::ffi::{c_char, c_int};

impl_trait!(RenameatSyscall,
    renameat(olddirfd: c_int, oldpath: *const c_char, newdirfd: c_int, newpath: *const c_char) -> c_int
);

impl_syscall2!(RenameatSyscallFacade, IoUringRenameatSyscall, RawRenameatSyscall,
    renameat(olddirfd: c_int, oldpath: *const c_char, newdirfd: c_int, newpath: *const c_char) -> c_int
);

impl_facade!(RenameatSyscallFacade, RenameatSyscall,
    renameat(olddirfd: c_int, oldpath: *const c_char, newdirfd: c_int, newpath: *const c_char) -> c_int
);

impl_io_uring!(IoUringRenameatSyscall, RenameatSyscall,
    renameat(olddirfd: c_int, oldpath: *const c_char, newdirfd: c_int, newpath: *const c_char) -> c_int
);

impl_raw!(RawRenameatSyscall, RenameatSyscall,
    renameat(olddirfd: c_int, oldpath: *const c_char, newdirfd: c_int, newpath: *const c_char) -> c_int
);
