use libc::pthread_t;

trait PthreadSelfSyscall {
    extern "C" fn pthread_self(&self) -> pthread_t;
}

impl_syscall!(PthreadSelfSyscallFacade, RawPthreadSelfSyscall,
    pthread_self() -> pthread_t
);

impl_facade!(PthreadSelfSyscallFacade, PthreadSelfSyscall,
    pthread_self() -> pthread_t
);

impl_raw!(RawPthreadSelfSyscall, PthreadSelfSyscall,
    pthread_self() -> pthread_t
);
