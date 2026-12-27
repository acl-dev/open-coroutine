use crate::co_pool::CoroutinePool;
use crate::common::beans::BeanFactory;
use crate::common::constants::{
    CURRENT_EVENT_LOOP_KEY, CoroutineState, PoolState, SLICE, SyscallName, SyscallState,
};
use crate::coroutine::local::{BindCoroutineContext, CoroutineLocal, CoroutineLocalGuard};
use crate::io::selector::{Event, Events, Poller, Selector};
use crate::scheduler::SchedulableCoroutine;
use crate::{error, impl_current_for, impl_display_by_debug, info, warn};
use dashmap::DashSet;
use rand::RngExt;
use std::ffi::c_int;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Error, ErrorKind};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

cfg_if::cfg_if! {
    if #[cfg(all(target_os = "linux", feature = "completion_io"))] {
        use dashmap::DashMap;
        use libc::{epoll_event, iovec, mode_t, msghdr, off_t, size_t, sockaddr, socklen_t};
        use std::ffi::{c_char, c_longlong, c_uint, c_void};
    }
}

cfg_if::cfg_if! {
    if #[cfg(all(windows, feature = "completion_io"))] {
        use dashmap::DashMap;
        use std::ffi::{c_longlong, c_uint};
        use windows_sys::core::{PCSTR, PSTR};
        use windows_sys::Win32::Networking::WinSock::{
            LPCONDITIONPROC, LPWSAOVERLAPPED_COMPLETION_ROUTINE, SEND_RECV_FLAGS, SOCKADDR,
            SOCKET, WSABUF,
        };
        use windows_sys::Win32::System::IO::OVERLAPPED;
    }
}

#[repr(C)]
#[derive(Debug)]
pub(crate) struct EventLoop<'e> {
    stop: Arc<(Mutex<bool>, Condvar)>,
    shared_stop: Arc<(Mutex<AtomicUsize>, Condvar)>,
    cpu: usize,
    #[cfg(any(
        all(target_os = "linux", feature = "completion_io"),
        all(windows, feature = "completion_io")
    ))]
    operator: crate::io::operator::Operator<'e>,
    #[allow(clippy::type_complexity)]
    #[cfg(any(
        all(target_os = "linux", feature = "completion_io"),
        all(windows, feature = "completion_io")
    ))]
    syscall_wait_table: DashMap<u64, Arc<(Mutex<Option<c_longlong>>, Condvar)>>,
    selector: Poller,
    pool: CoroutinePool<'e>,
    phantom_data: PhantomData<&'e EventLoop<'e>>,
}

impl Drop for EventLoop<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        self.stop_sync(Duration::from_secs(30))
            .unwrap_or_else(|e| panic!("Failed to stop event-loop {} due to {e} !", self.name()));
        assert_eq!(
            PoolState::Stopped,
            self.state(),
            "The event-loop is not stopped !"
        );
    }
}

impl<'e> Deref for EventLoop<'e> {
    type Target = CoroutinePool<'e>;

    fn deref(&self) -> &Self::Target {
        &self.pool
    }
}

impl DerefMut for EventLoop<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.pool
    }
}

impl Default for EventLoop<'_> {
    fn default() -> Self {
        // 随机是因为一般这个方法仅用于测试
        let cores = crate::common::constants::core_ids();
        let core = cores[rand::rng().random_range(0..cores.len())];
        Self::new(
            format!("open-coroutine-event-loop-{}", core.id),
            core.id,
            crate::common::constants::DEFAULT_STACK_SIZE,
            0,
            65536,
            0,
            Arc::new((Mutex::new(AtomicUsize::new(0)), Condvar::new())),
        )
        .expect("create event-loop failed")
    }
}

static COROUTINE_TOKENS: LazyLock<DashSet<u64>> = LazyLock::new(DashSet::new);

impl<'e> EventLoop<'e> {
    pub(super) fn new(
        name: String,
        cpu: usize,
        stack_size: usize,
        min_size: usize,
        max_size: usize,
        keep_alive_time: u64,
        shared_stop: Arc<(Mutex<AtomicUsize>, Condvar)>,
    ) -> std::io::Result<Self> {
        Ok(EventLoop {
            stop: Arc::new((Mutex::new(false), Condvar::new())),
            shared_stop,
            cpu,
            #[cfg(any(
                all(target_os = "linux", feature = "completion_io"),
                all(windows, feature = "completion_io")
            ))]
            operator: crate::io::operator::Operator::new(cpu)?,
            #[cfg(any(
                all(target_os = "linux", feature = "completion_io"),
                all(windows, feature = "completion_io")
            ))]
            syscall_wait_table: DashMap::new(),
            selector: Poller::new()?,
            pool: CoroutinePool::new(name, stack_size, min_size, max_size, keep_alive_time),
            phantom_data: PhantomData,
        })
    }

    /// Try to cancel a task from `CoroutinePool`.
    pub(super) fn try_cancel_task(task_id: u64) {
        CoroutinePool::try_cancel_task(task_id);
    }

    fn token(syscall_name: SyscallName) -> u64 {
        // Coroutine path: consistent hash of (coroutine_name).
        if let Some(co) = SchedulableCoroutine::current() {
            let co_id = co.id();
            _ = COROUTINE_TOKENS.insert(co_id);
            return co_id;
        }
        // Thread path: consistent hash of (thread_id, syscall_name).
        let mut hasher = DefaultHasher::new();
        crate::signal::current_thread_id().hash(&mut hasher);
        std::mem::discriminant(&syscall_name).hash(&mut hasher);
        let token = hasher.finish();
        if SyscallName::nio() != syscall_name {
            eprintln!("generate token:{token} for {syscall_name}");
        }
        token
    }

    pub(super) fn add_read_event(&self, fd: c_int) -> std::io::Result<()> {
        self.selector
            .add_read_event(fd, EventLoop::token(SyscallName::nio()))
    }

    pub(super) fn add_write_event(&self, fd: c_int) -> std::io::Result<()> {
        self.selector
            .add_write_event(fd, EventLoop::token(SyscallName::nio()))
    }

    pub(super) fn del_event(&self, fd: c_int) -> std::io::Result<()> {
        self.selector.del_event(fd)
    }

    pub(super) fn del_read_event(&self, fd: c_int) -> std::io::Result<()> {
        self.selector.del_read_event(fd)
    }

    pub(super) fn del_write_event(&self, fd: c_int) -> std::io::Result<()> {
        self.selector.del_write_event(fd)
    }

    pub(super) fn wait_event(&mut self, timeout: Option<Duration>) -> std::io::Result<()> {
        let left_time = if SchedulableCoroutine::current().is_some() {
            timeout
        } else {
            let _guard = CoroutineLocalGuard::enter(self);
            if let Some(time) = timeout {
                Some(
                    self.pool
                        .try_timed_schedule_task(time)
                        .map(Duration::from_nanos)?,
                )
            } else {
                self.pool.try_schedule_task()?;
                None
            }
        };
        self.wait_just(left_time)
    }

    /// Wait events happen.
    pub(super) fn timed_wait_just(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        let timeout_time = timeout.map_or(u64::MAX, crate::common::get_timeout_time);
        loop {
            let left_time = timeout_time
                .saturating_sub(crate::common::now())
                .min(10_000_000);
            if left_time == 0 {
                //timeout
                return self.wait_just(Some(Duration::ZERO));
            }
            self.wait_just(Some(Duration::from_nanos(left_time)))?;
        }
    }

    pub(super) fn wait_just(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        let mut left_time = timeout;
        if let Some(time) = left_time {
            let timestamp = crate::common::get_timeout_time(time);
            if let Some(co) = SchedulableCoroutine::current()
                && let CoroutineState::Syscall((), syscall_name, SyscallState::Executing) =
                    co.state()
            {
                let new_state = SyscallState::Suspend(timestamp);
                if co.syscall((), syscall_name, new_state).is_err() {
                    error!(
                        "{} change to syscall {} {} failed !",
                        co.name(),
                        syscall_name,
                        new_state
                    );
                }
            }
            if let Some(suspender) = crate::scheduler::SchedulableSuspender::current() {
                suspender.until(timestamp);
                //回来的时候等待的时间已经到了
                left_time = Some(Duration::ZERO);
            }
            if let Some(co) = SchedulableCoroutine::current()
                && let CoroutineState::Syscall(
                    (),
                    syscall_name,
                    SyscallState::Callback | SyscallState::Timeout,
                ) = co.state()
            {
                let new_state = SyscallState::Executing;
                if co.syscall((), syscall_name, new_state).is_err() {
                    error!(
                        "{} change to syscall {} {} failed !",
                        co.name(),
                        syscall_name,
                        new_state
                    );
                }
            }
        }

        cfg_if::cfg_if! {
            if #[cfg(all(target_os = "linux", feature = "completion_io"))] {
                match self.adapt_io_uring(left_time) {
                    Ok(t) => left_time = t,
                    Err(ref e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            } else if #[cfg(all(windows, feature = "completion_io"))] {
                left_time = self.adapt_iocp(left_time)?;
            }
        }

        // use epoll/kevent/iocp
        let mut events = Events::with_capacity(1024);
        // mio 1.x does not internally retry on EINTR, so handle it here
        match self.selector.select(&mut events, left_time) {
            Ok(()) => {}
            Err(ref e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
        #[allow(clippy::explicit_iter_loop)]
        for event in events.iter() {
            let token = event.get_token();
            if event.readable() || event.writable() {
                self.resume(token);
            }
        }
        Ok(())
    }

    #[cfg(all(target_os = "linux", feature = "completion_io"))]
    fn adapt_io_uring(&self, mut left_time: Option<Duration>) -> std::io::Result<Option<Duration>> {
        if crate::io::operator::support_io_uring() {
            // use io_uring
            let (_count, mut cq, left) = self.operator.select(left_time, 0)?;
            // Always process CQEs: `_count` is the number of SQEs submitted, not
            // the number of CQEs available.  In SQPOLL mode the SQ poll thread may
            // have already consumed all pending SQEs, making `_count == 0` even
            // when completed CQEs are sitting in the completion queue.
            for cqe in &mut cq {
                let token = cqe.user_data();
                if crate::common::constants::IO_URING_TIMEOUT_USERDATA == token {
                    continue;
                }
                // resolve completed read/write tasks
                let result = c_longlong::from(cqe.result());
                if let Some((_, pair)) = self.syscall_wait_table.remove(&token) {
                    let (lock, cvar) = &*pair;
                    let mut pending = lock.lock().expect("lock failed");
                    *pending = Some(result);
                    cvar.notify_one();
                }
                self.resume(token);
            }
            if left != left_time {
                left_time = Some(left.unwrap_or(Duration::ZERO));
            }
        }
        Ok(left_time)
    }

    #[cfg(all(windows, feature = "completion_io"))]
    fn adapt_iocp(&self, mut left_time: Option<Duration>) -> std::io::Result<Option<Duration>> {
        // use IOCP
        let (count, mut cq, left) = self.operator.select(left_time, 0)?;
        if count > 0 {
            for cqe in &mut cq {
                let token = cqe.token;
                if let Some((_, pair)) = self.syscall_wait_table.remove(&token) {
                    let (lock, cvar) = &*pair;
                    let mut pending = lock.lock().expect("lock failed");
                    *pending = Some(cqe.result);
                    cvar.notify_one();
                }
                self.resume(token);
            }
        }
        if left != left_time {
            left_time = Some(left.unwrap_or(Duration::ZERO));
        }
        Ok(left_time)
    }

    fn resume(&self, token: u64) {
        if COROUTINE_TOKENS.remove(&token).is_none() {
            return;
        }
        self.try_resume(token);
    }

    pub(super) fn start(self) -> std::io::Result<Arc<Self>>
    where
        'e: 'static,
    {
        // init stop flag
        {
            let (lock, cvar) = &*self.stop;
            let mut pending = lock.lock().expect("lock failed");
            *pending = true;
            cvar.notify_one();
        }
        let thread_name = self.get_thread_name();
        let bean_name = self.name().to_string().leak();
        let bean_name_in_thread = self.name().to_string().leak();
        // The bean owns an `Arc` clone so `start` can return a real `Arc`:
        // `Arc::from_raw` on the bean's `&EventLoop` would treat the memory
        // before it as refcounts and corrupt the heap on drop. The `Arc`
        // does cross threads (the loop thread reaches it through the bean),
        // `EventLoop` is only `!Send`/`!Sync` on paper.
        #[allow(clippy::arc_with_non_send_sync)]
        let event_loop = Arc::new(self);
        BeanFactory::init_bean(bean_name, event_loop.clone());
        BeanFactory::init_bean(
            &thread_name,
            std::thread::Builder::new()
                .name(thread_name.clone())
                .spawn(move || {
                    let consumer = unsafe {
                        BeanFactory::get_bean::<Arc<Self>>(bean_name_in_thread)
                            .map(|arc| &mut *(Arc::as_ptr(arc) as *mut Self))
                    }
                    .unwrap_or_else(|| panic!("bean {bean_name_in_thread} not exist !"));
                    {
                        let (lock, cvar) = &*consumer.shared_stop.clone();
                        let started = lock.lock().expect("lock failed");
                        _ = started.fetch_add(1, Ordering::Release);
                        cvar.notify_one();
                    }
                    // thread per core; a failed bind leaves the thread
                    // floating, so surface it instead of only logging `false`.
                    if core_affinity::set_for_current(core_affinity::CoreId { id: consumer.cpu }) {
                        info!(
                            "{} has started, bind to CPU:{}",
                            consumer.name(),
                            consumer.cpu
                        );
                    } else {
                        warn!(
                            "{} has started, but failed to bind to CPU:{}",
                            consumer.name(),
                            consumer.cpu
                        );
                    }
                    let _current = Self::enter_current(consumer);
                    while PoolState::Running == consumer.state()
                        || !consumer.is_local_empty()
                        || consumer.get_running_size() > 0
                    {
                        _ = consumer.wait_event(Some(SLICE));
                    }
                    // notify stop flags
                    {
                        let (lock, cvar) = &*consumer.stop.clone();
                        let mut pending = lock.lock().expect("lock failed");
                        *pending = false;
                        cvar.notify_one();
                    }
                    {
                        let (lock, cvar) = &*consumer.shared_stop.clone();
                        let started = lock.lock().expect("lock failed");
                        _ = started.fetch_sub(1, Ordering::Release);
                        cvar.notify_one();
                    }
                    info!("{} has exited", consumer.name());
                })?,
        );
        Ok(event_loop)
    }

    fn get_thread_name(&self) -> String {
        format!("{}-thread", self.name())
    }

    pub(super) fn stop_sync(&mut self, wait_time: Duration) -> std::io::Result<()> {
        match self.state() {
            PoolState::Running => {
                assert_eq!(PoolState::Running, self.stopping()?);
                self.do_stop_sync(wait_time)
            }
            PoolState::Stopping => self.do_stop_sync(wait_time),
            PoolState::Stopped => Ok(()),
        }
    }

    fn do_stop_sync(&mut self, wait_time: Duration) -> std::io::Result<()> {
        let timeout_time = crate::common::get_timeout_time(wait_time);
        loop {
            let left_time = timeout_time.saturating_sub(crate::common::now());
            if 0 == left_time {
                return Err(Error::new(ErrorKind::TimedOut, "stop timeout !"));
            }
            self.wait_event(Some(Duration::from_nanos(left_time).min(SLICE)))?;
            if self.is_local_empty() && self.get_running_size() == 0 {
                assert_eq!(PoolState::Stopping, self.stopped()?);
                return Ok(());
            }
        }
    }

    pub(super) fn stop(&self, wait_time: Duration) -> std::io::Result<()> {
        match self.state() {
            PoolState::Running => {
                if BeanFactory::remove_bean::<JoinHandle<()>>(&self.get_thread_name()).is_some() {
                    assert_eq!(PoolState::Running, self.stopping()?);
                    return self.do_stop(wait_time);
                }
                Err(Error::new(
                    ErrorKind::Unsupported,
                    "use EventLoop::stop_sync instead !",
                ))
            }
            PoolState::Stopping => self.do_stop(wait_time),
            PoolState::Stopped => Ok(()),
        }
    }

    fn do_stop(&self, wait_time: Duration) -> std::io::Result<()> {
        //开启了单独的线程
        let (lock, cvar) = &*self.stop;
        let result = cvar
            .wait_timeout_while(
                lock.lock().expect("lock failed"),
                wait_time,
                |&mut pending| pending,
            )
            .expect("lock failed");
        if result.1.timed_out() {
            return Err(Error::new(ErrorKind::TimedOut, "stop timeout !"));
        }
        assert_eq!(PoolState::Stopping, self.stopped()?);
        assert!(BeanFactory::remove_bean::<Arc<Self>>(self.name()).is_some());
        Ok(())
    }
}

impl_current_for!(EVENT_LOOP, EventLoop<'e>, CURRENT_EVENT_LOOP_KEY);

impl BindCoroutineContext for EventLoop<'_> {
    fn bind_context(&self, local: &CoroutineLocal<'_>) {
        _ = local.put_ref(CURRENT_EVENT_LOOP_KEY, self);
    }

    fn unbind_context(&self, local: &CoroutineLocal<'_>) {
        _ = local.remove_ref::<Self>(CURRENT_EVENT_LOOP_KEY);
    }
}

impl_display_by_debug!(EventLoop<'e>);

macro_rules! impl_io_uring {
    ( $syscall: ident($($arg: ident : $arg_type: ty),* $(,)?) -> $result: ty ) => {
        #[cfg(all(target_os = "linux", feature = "completion_io"))]
        impl EventLoop<'_> {
            pub(super) fn $syscall(
                &self,
                $($arg: $arg_type),*
            ) -> std::io::Result<Arc<(Mutex<Option<c_longlong>>, Condvar)>> {
                let token = EventLoop::token(SyscallName::$syscall);
                // Register the wait entry before submitting: a completion can
                // be consumed by the adapt loop as soon as the operation is
                // in, and a missing entry would drop the result on the floor.
                let arc = Arc::new((Mutex::new(None), Condvar::new()));
                assert!(
                    self.syscall_wait_table.insert(token, arc.clone()).is_none(),
                    "The previous token was not retrieved in a timely manner"
                );
                if let Err(e) = self.operator.$syscall(token, $($arg, )*) {
                    _ = self.syscall_wait_table.remove(&token);
                    return Err(e);
                }
                Ok(arc)
            }
        }
    }
}

impl_io_uring!(epoll_ctl(epfd: c_int, op: c_int, fd: c_int, event: *mut epoll_event) -> c_int);
impl_io_uring!(socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int);
impl_io_uring!(accept(fd: c_int, addr: *mut sockaddr, len: *mut socklen_t) -> c_int);
impl_io_uring!(accept4(fd: c_int, addr: *mut sockaddr, len: *mut socklen_t, flg: c_int) -> c_int);
impl_io_uring!(shutdown(fd: c_int, how: c_int) -> c_int);
impl_io_uring!(connect(fd: c_int, address: *const sockaddr, len: socklen_t) -> c_int);
impl_io_uring!(close(fd: c_int) -> c_int);
impl_io_uring!(recv(fd: c_int, buf: *mut c_void, len: size_t, flags: c_int) -> ssize_t);
impl_io_uring!(read(fd: c_int, buf: *mut c_void, count: size_t) -> ssize_t);
impl_io_uring!(pread(fd: c_int, buf: *mut c_void, count: size_t, offset: off_t) -> ssize_t);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_io_uring!(
    pread64(fd: c_int, buf: *mut c_void, count: size_t, offset: libc::off64_t) -> ssize_t
);
impl_io_uring!(readv(fd: c_int, iov: *const iovec, iovcnt: c_int) -> ssize_t);
impl_io_uring!(preadv(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t);
impl_io_uring!(recvmsg(fd: c_int, msg: *mut msghdr, flags: c_int) -> ssize_t);
impl_io_uring!(send(fd: c_int, buf: *const c_void, len: size_t, flags: c_int) -> ssize_t);
impl_io_uring!(
    sendto(
        fd: c_int,
        buf: *const c_void,
        len: size_t,
        flags: c_int,
        addr: *const sockaddr,
        addrlen: socklen_t,
    ) -> ssize_t
);
impl_io_uring!(write(fd: c_int, buf: *const c_void, count: size_t) -> ssize_t);
impl_io_uring!(pwrite(fd: c_int, buf: *const c_void, count: size_t, offset: off_t) -> ssize_t);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_io_uring!(
    pwrite64(fd: c_int, buf: *const c_void, count: size_t, offset: libc::off64_t) -> ssize_t
);
impl_io_uring!(writev(fd: c_int, iov: *const iovec, iovcnt: c_int) -> ssize_t);
impl_io_uring!(pwritev(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t);
impl_io_uring!(sendmsg(fd: c_int, msg: *const msghdr, flags: c_int) -> ssize_t);
impl_io_uring!(fsync(fd: c_int) -> c_int);
impl_io_uring!(mkdirat(dirfd: c_int, pathname: *const c_char, mode: mode_t) -> c_int);
impl_io_uring!(
    renameat(
        olddirfd: c_int,
        oldpath: *const c_char,
        newdirfd: c_int,
        newpath: *const c_char,
    ) -> c_int
);
impl_io_uring!(
    renameat2(
        olddirfd: c_int,
        oldpath: *const c_char,
        newdirfd: c_int,
        newpath: *const c_char,
        flags: c_uint,
    ) -> c_int
);

macro_rules! impl_iocp {
    ( $syscall: ident($($arg: ident : $arg_type: ty),* $(,)?) -> $result: ty ) => {
        #[cfg(all(windows, feature = "completion_io"))]
        impl EventLoop<'_> {
            #[allow(non_snake_case, clippy::too_many_arguments)]
            pub(super) fn $syscall(
                &self,
                $($arg: $arg_type),*
            ) -> std::io::Result<Arc<(Mutex<Option<c_longlong>>, Condvar)>> {
                let token = EventLoop::token(SyscallName::$syscall);
                // Register the wait entry before submitting: a completion can
                // be consumed by the adapt loop as soon as the operation is
                // in, and a missing entry would drop the result on the floor.
                let arc = Arc::new((Mutex::new(None), Condvar::new()));
                assert!(
                    self.syscall_wait_table.insert(token, arc.clone()).is_none(),
                    "The previous token was not retrieved in a timely manner"
                );
                if let Err(e) = self.operator.$syscall(token, $($arg, )*) {
                    _ = self.syscall_wait_table.remove(&token);
                    return Err(e);
                }
                Ok(arc)
            }
        }
    }
}

impl_iocp!(accept(fd: SOCKET, addr: *mut SOCKADDR, len: *mut c_int) -> c_int);
impl_iocp!(
    WSAAccept(
        fd: SOCKET,
        address: *mut SOCKADDR,
        address_len: *mut c_int,
        lpfncondition: LPCONDITIONPROC,
        dwcallbackdata: usize,
    ) -> c_int
);
impl_iocp!(recv(fd: SOCKET, buf: PSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int);
impl_iocp!(
    WSARecv(
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: c_uint,
        lpnumberofbytesrecvd: *mut c_uint,
        lpflags: *mut c_uint,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> c_int
);
impl_iocp!(send(fd: SOCKET, buf: PCSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int);
impl_iocp!(
    WSASend(
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: c_uint,
        lpnumberofbytesrecvd: *mut c_uint,
        dwflags: c_uint,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> c_int
);

#[cfg(test)]
mod tests {
    use crate::io::event_loop::EventLoop;
    use std::time::Duration;

    #[test]
    fn test_simple() -> std::io::Result<()> {
        #[cfg(feature = "ci")]
        let _guard = crate::common::ci::Guard::init();
        let mut event_loop = EventLoop::default();
        event_loop.set_max_size(1);
        _ = event_loop.submit_task(None, |_| panic!("test panic, just ignore it"), None, None)?;
        _ = event_loop.submit_task(
            None,
            |_| {
                println!("2");
                Some(2)
            },
            None,
            None,
        )?;
        event_loop.stop_sync(Duration::from_secs(3))
    }

    #[test]
    fn test_simple_auto() -> std::io::Result<()> {
        #[cfg(feature = "ci")]
        let _guard = crate::common::ci::Guard::init();
        let event_loop = EventLoop::default().start()?;
        event_loop.set_max_size(1);
        _ = event_loop.submit_task(None, |_| panic!("test panic, just ignore it"), None, None)?;
        _ = event_loop.submit_task(
            None,
            |_| {
                println!("2");
                Some(2)
            },
            None,
            None,
        )?;
        event_loop.stop(Duration::from_secs(3))
    }
}
