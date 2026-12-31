#[cfg(unix)]
use std::ffi::c_int;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// CI tools.
#[cfg(feature = "ci")]
pub mod ci;

/// Constants.
pub mod constants;

/// Cross-platform file descriptor / handle description.
pub mod fd;

/// Check <https://www.rustwiki.org.cn/en/reference/introduction.html> for help information.
pub(crate) mod macros;

/// `BeanFactory` impls.
pub mod beans;

/// Suppose a thread in a work-stealing scheduler is idle and looking for the next task to run. To
/// find an available task, it might do the following:
///
/// 1. Try popping one task from the local worker queue.
/// 2. Try popping and stealing tasks from another local worker queue.
/// 3. Try popping and stealing a batch of tasks from the global injector queue.
///
/// A queue implementation of work-stealing strategy:
///
/// # Examples
///
/// ```
/// use open_coroutine_core::common::work_steal::WorkStealQueue;
///
/// let queue = WorkStealQueue::new(2, 64);
/// queue.push(6);
/// queue.push(7);
///
/// let local0 = queue.local_queue();
/// local0.push(2);
/// local0.push(3);
/// local0.push(4);
/// local0.push(5);
///
/// let local1 = queue.local_queue();
/// local1.push(0);
/// local1.push(1);
/// for i in 0..8 {
///     assert_eq!(local1.pop(), Some(i));
/// }
/// assert_eq!(local0.pop(), None);
/// assert_eq!(local1.pop(), None);
/// assert_eq!(queue.pop(), None);
/// ```
///
#[doc = include_str!("../../docs/en/work-steal.md")]
pub mod work_steal;

/// Suppose a thread in a work-stealing scheduler is idle and looking for the next task to run. To
/// find an available task, it might do the following:
///
/// 1. Try popping one task from the local worker queue.
/// 2. Try popping and stealing tasks from another local worker queue.
/// 3. Try popping and stealing a batch of tasks from the global injector queue.
///
/// A queue implementation of work-stealing strategy:
///
/// # Examples
///
/// ```
/// use open_coroutine_core::common::ordered_work_steal::OrderedWorkStealQueue;
///
/// let queue = OrderedWorkStealQueue::new(2, 64);
/// for i in 6..8 {
///     queue.push_with_priority(i, i);
/// }
/// let local0 = queue.local_queue();
/// for i in 2..6 {
///    local0.push_with_priority(i, i);
/// }
/// let local1 = queue.local_queue();
/// for i in 0..2 {
///     local1.push_with_priority(i, i);
/// }
/// for i in 0..8 {
///     assert_eq!(local1.pop(), Some(i));
/// }
/// assert_eq!(local0.pop(), None);
/// assert_eq!(local1.pop(), None);
/// assert_eq!(queue.pop(), None);
/// ```
///
#[doc = include_str!("../../docs/en/ordered-work-steal.md")]
pub mod ordered_work_steal;

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn linux_version_code() -> c_int;
}

/// Get linux kernel version number.
#[must_use]
#[cfg(target_os = "linux")]
pub fn kernel_version(major: c_int, patchlevel: c_int, sublevel: c_int) -> c_int {
    ((major) << 16) + ((patchlevel) << 8) + if (sublevel) > 255 { 255 } else { sublevel }
}

/// Get current linux kernel version number.
#[must_use]
#[cfg(target_os = "linux")]
pub fn current_kernel_version() -> c_int {
    unsafe { linux_version_code() }
}

/// Get the current monotonic time in ns.
///
/// The value is always at least 1 so 0 can keep meaning "no timestamp".
#[must_use]
pub fn now() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    let elapsed = START.elapsed();
    u64::try_from(elapsed.as_nanos())
        .unwrap_or(u64::MAX)
        .saturating_add(1)
}

/// Current ns time add `dur`.
#[must_use]
pub fn get_timeout_time(dur: Duration) -> u64 {
    u64::try_from(dur.as_nanos()).map_or(u64::MAX, |d| d.saturating_add(now()))
}

/// Get the current wall clock in ns since `UNIX_EPOCH`.
///
/// Only for OS ABIs that require `CLOCK_REALTIME` timestamps, such as
/// `pthread_cond_timedwait`'s `abstime`.
#[allow(dead_code)]
#[cfg(unix)]
#[must_use]
pub(crate) fn wall_now() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("1970-01-01 00:00:00 UTC was {} seconds ago!")
            .as_nanos(),
    )
    .unwrap_or(u64::MAX)
}

/// Iterates `total` in `slice`-sized pieces, with the remainder as the last
/// piece. `None` stands for an unbounded wait and yields `slice` forever; a
/// zero `total` yields nothing.
pub fn wait_slices(total: Option<Duration>, slice: Duration) -> impl Iterator<Item = Duration> {
    let mut left = total;
    std::iter::from_fn(move || {
        if let Some(remaining) = left {
            if remaining.is_zero() {
                return None;
            }
            let next = remaining.min(slice);
            left = Some(remaining.saturating_sub(next));
            Some(next)
        } else {
            Some(slice)
        }
    })
}

/// Converts a kernel `timespec` into a `Duration`.
///
/// `libc` (and therefore `std::time::Duration`) implements no `From`/`TryFrom`
/// between the two types, and the orphan rules forbid adding one here, so
/// this is the shared conversion. Invalid timespecs (negative fields or
/// `tv_nsec >= 1_000_000_000`) are reported as `Err(EINVAL)`.
#[cfg(unix)]
pub fn duration_from_timespec(ts: &libc::timespec) -> Result<Duration, c_int> {
    if ts.tv_sec < 0 || !(0..1_000_000_000).contains(&ts.tv_nsec) {
        return Err(libc::EINVAL);
    }
    Ok(Duration::new(
        u64::try_from(ts.tv_sec).expect("tv_sec checked non-negative"),
        u32::try_from(ts.tv_nsec).expect("tv_nsec checked in range"),
    ))
}

/// Converts a kernel `timeval` into a `Duration`, validating it the way the
/// kernel `select` does (negative fields or `tv_usec >= 1_000_000` are
/// rejected with `EINVAL`).
#[cfg(unix)]
pub fn duration_from_timeval(tv: &libc::timeval) -> Result<Duration, c_int> {
    if tv.tv_sec < 0 || !(0..1_000_000).contains(&tv.tv_usec) {
        return Err(libc::EINVAL);
    }
    let secs = u64::try_from(tv.tv_sec).expect("tv_sec checked non-negative");
    let usecs = u32::try_from(tv.tv_usec).expect("tv_usec checked in range");
    Ok(Duration::from_secs(secs).saturating_add(Duration::from_micros(u64::from(usecs))))
}

/// Writes `dur` into a kernel `timeval` (seconds + microseconds).
#[cfg(unix)]
pub fn duration_into_timeval(dur: Duration, tv: &mut libc::timeval) {
    let total_usec = dur.as_micros();
    let previous = (tv.tv_sec, tv.tv_usec);
    tv.tv_sec = (total_usec / 1_000_000).try_into().unwrap_or(previous.0);
    tv.tv_usec = (total_usec % 1_000_000).try_into().unwrap_or(previous.1);
}

/// Get the page size of this system.
pub fn page_size() -> usize {
    static PAGE_SIZE: AtomicUsize = AtomicUsize::new(0);
    let mut ret = PAGE_SIZE.load(Ordering::Relaxed);
    if ret == 0 {
        unsafe {
            cfg_if::cfg_if! {
                if #[cfg(windows)] {
                    let mut info = std::mem::zeroed();
                    windows_sys::Win32::System::SystemInformation::GetSystemInfo(&raw mut info);
                    ret = usize::try_from(info.dwPageSize).expect("get page size failed");
                } else {
                    ret = usize::try_from(libc::sysconf(libc::_SC_PAGESIZE)).expect("get page size failed");
                }
            }
        }
        PAGE_SIZE.store(ret, Ordering::Relaxed);
    }
    ret
}

/// Recommended read zone size for coroutines.
pub fn default_red_zone() -> usize {
    static DEFAULT_RED_ZONE: AtomicUsize = AtomicUsize::new(0);
    let mut ret = DEFAULT_RED_ZONE.load(Ordering::Relaxed);
    if ret == 0 {
        cfg_if::cfg_if! {
            if #[cfg(windows)] {
                ret = 32 * 1024 + page_size() * 3;
            } else {
                ret = 16 * 1024 + page_size();
            }
        }
        DEFAULT_RED_ZONE.store(ret, Ordering::Relaxed);
    }
    ret
}

#[allow(missing_docs)]
#[repr(C)]
#[derive(Debug, Default)]
pub struct CondvarBlocker {
    mutex: std::sync::Mutex<bool>,
    condvar: std::sync::Condvar,
}

impl CondvarBlocker {
    /// Block current thread for a while.
    pub fn block(&self, dur: Duration) {
        _ = self.condvar.wait_timeout_while(
            self.mutex.lock().expect("lock failed"),
            dur,
            |&mut condition| !condition,
        );
        let mut condition = self.mutex.lock().expect("lock failed");
        *condition = false;
    }

    /// Notify by other thread.
    pub fn notify(&self) {
        let mut condition = self.mutex.lock().expect("lock failed");
        // true means the condition is ready, the other thread can continue.
        *condition = true;
        self.condvar.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn blocker() {
        let start = now();
        let blocker = Arc::new(CondvarBlocker::default());
        let clone = blocker.clone();
        _ = std::thread::spawn(move || {
            blocker.notify();
        });
        clone.block(Duration::from_secs(3));
        assert!(now() - start < 1_000_000_000);
    }

    #[test]
    fn monotonic_clock_advances() {
        let start = now();
        assert_ne!(start, 0);
        std::thread::sleep(Duration::from_millis(1));
        assert!(now() > start);
        assert!(get_timeout_time(Duration::from_millis(50)) > start);
        assert_eq!(get_timeout_time(Duration::MAX), u64::MAX);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test() {
        assert!(current_kernel_version() > kernel_version(2, 7, 0))
    }
}
