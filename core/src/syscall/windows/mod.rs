macro_rules! impl_syscall {
    (
        $facade_struct_name:ident, $iocp_struct_name: ident, $nio_struct_name: ident, $raw_struct_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> $result: ty
    ) => {
        #[must_use]
        pub extern "system" fn $syscall(
            $($arg: $arg_type),*
        ) -> $result {
            cfg_if::cfg_if! {
                if #[cfg(all(windows, feature = "iocp"))] {
                    static CHAIN: std::sync::LazyLock<
                        $facade_struct_name<$iocp_struct_name<$nio_struct_name<$raw_struct_name>>>
                    > = std::sync::LazyLock::new(Default::default);
                } else {
                    static CHAIN: std::sync::LazyLock<$facade_struct_name<$nio_struct_name<$raw_struct_name>>> =
                        std::sync::LazyLock::new(Default::default);
                }
            }
            CHAIN.$syscall($($arg, )*)
        }
    };
    (
        $facade_struct_name:ident, $nio_struct_name: ident, $raw_struct_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> $result: ty
    ) => {
        #[must_use]
        pub extern "system" fn $syscall(
            $($arg: $arg_type),*
        ) -> $result {
            static CHAIN: std::sync::LazyLock<$facade_struct_name<$nio_struct_name<$raw_struct_name>>> =
                std::sync::LazyLock::new(Default::default);
            CHAIN.$syscall($($arg, )*)
        }
    };
    (
        $facade_struct_name:ident, $struct_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> $result: ty
    ) => {
        #[must_use]
        pub extern "system" fn $syscall(
            $($arg: $arg_type),*
        ) -> $result {
            static CHAIN: std::sync::LazyLock<$facade_struct_name<$struct_name >> =
                std::sync::LazyLock::new(Default::default);
            CHAIN.$syscall($($arg, )*)
        }
    };
}

/// Declares a syscall trait: `trait XSyscall { extern "system" fn name(&self, ..) -> ..; }`.
#[allow(unused_macros, unused_macro_rules)]
macro_rules! impl_trait {
    (
        $trait_name:ident,
        $syscall:ident($($arg:ident : $arg_type:ty),* $(,)?) -> $ret:ty
    ) => {
        trait $trait_name {
            extern "system" fn $syscall(&self, $($arg: $arg_type),*) -> $ret;
        }
    };
}

macro_rules! impl_facade {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            extern "system" fn $syscall(
                &self,
                $($arg: $arg_type),*
            ) -> $result {
                if $crate::syscall::is_bypass() || $crate::syscall::is_reentrant() {
                    return self.inner.$syscall($($arg, )*);
                }
                let _guard = $crate::syscall::ReentrantGuard::new();
                let syscall_name = $crate::common::constants::SyscallName::$syscall;
                $crate::info!("enter syscall {}", syscall_name);
                if let Some(co) = $crate::scheduler::SchedulableCoroutine::current() {
                    let new_state = $crate::common::constants::SyscallState::Executing;
                    if co.syscall((), syscall_name, new_state).is_err() {
                        $crate::error!("{} change to syscall {} {} failed !",
                            co.name(), syscall_name, new_state
                        );
                    }
                }
                let r = self.inner.$syscall($($arg, )*);
                // Save errno immediately—logging and coroutine bookkeeping
                // call Win32 APIs (e.g. CreateFileW) that clobber GetLastError().
                let saved_errno = std::io::Error::last_os_error();
                if let Some(co) = $crate::scheduler::SchedulableCoroutine::current() {
                    if co.running().is_err() {
                        $crate::error!("{} change to running state failed !", co.name());
                    }
                }
                $crate::info!("exit syscall {} {:?} {}", syscall_name, r, saved_errno);
                // Restore errno so callers see the correct error.
                if let Some(e) = saved_errno.raw_os_error() {
                    $crate::syscall::set_errno(
                        u32::try_from(e).unwrap_or_default()
                    );
                }
                r
            }
        }
    }
}

#[allow(unused_macros)]
macro_rules! impl_iocp {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        #[cfg(all(windows, feature = "iocp"))]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        #[cfg(all(windows, feature = "iocp"))]
        impl<I: $trait_name> $trait_name for $struct_name<I> {
            extern "system" fn $syscall(
                &self,
                $($arg: $arg_type),*
            ) -> $result {
                use $crate::common::constants::{CoroutineState, SyscallState};
                use $crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};

                if $crate::syscall::is_bypass() {
                    return self.inner.$syscall($($arg, )*);
                }

                if let Ok(arc) = $crate::io::EventLoops::$syscall($($arg, )*) {
                    if let Some(co) = SchedulableCoroutine::current() {
                        if let CoroutineState::Syscall((), syscall, SyscallState::Executing) = co.state()
                        {
                            let new_state = SyscallState::Suspend(u64::MAX);
                            if co.syscall((), syscall, new_state).is_err() {
                                $crate::error!(
                                    "{} change to syscall {} {} failed !",
                                    co.name(), syscall, new_state
                                );
                            }
                        }
                    }
                    if let Some(suspender) = SchedulableSuspender::current() {
                        suspender.suspend();
                        //回来的时候，系统调用已经执行完了
                    }
                    if let Some(co) = SchedulableCoroutine::current() {
                        if let CoroutineState::Syscall((), syscall, syscall_state) = co.state() {
                            match syscall_state {
                                SyscallState::Timeout => {
                                    $crate::syscall::set_errno(
                                        windows_sys::Win32::Networking::WinSock::WSAETIMEDOUT
                                            .try_into()
                                            .expect("errno overflow"),
                                    );
                                    return <$result>::try_from(-1)
                                        .unwrap_or_else(|_| <$result>::MAX);
                                }
                                SyscallState::Callback => {
                                    let new_state = SyscallState::Executing;
                                    if co.syscall((), syscall, new_state).is_err() {
                                        $crate::error!(
                                            "{} change to syscall {} {} failed !",
                                            co.name(), syscall, new_state
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    let (lock, cvar) = &*arc;
                    let syscall_result = cvar
                        .wait_while(lock.lock().expect("lock failed"),
                            |&mut result| result.is_none()
                        )
                        .expect("lock failed")
                        .expect("no syscall result");
                    if syscall_result < 0 {
                        $crate::syscall::set_errno((-syscall_result).try_into().expect("errno overflow"));
                        return <$result>::try_from(-1).unwrap_or_else(|_| <$result>::MAX);
                    }
                    return <$result>::try_from(syscall_result).expect("overflow");
                }
                self.inner.$syscall($($arg, )*)
            }
        }
    }
}

#[allow(unused_macros)]
macro_rules! impl_iocp_read {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident($fd: ident : $fd_type: ty, $($arg: ident : $arg_type: ty),*) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        #[cfg(all(windows, feature = "iocp"))]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        #[cfg(all(windows, feature = "iocp"))]
        impl<I: $trait_name> $trait_name for $struct_name<I> {
            extern "system" fn $syscall(
                &self,
                $fd: $fd_type,
                $($arg: $arg_type),*
            ) -> $result {
                use $crate::common::constants::{CoroutineState, SyscallState};
                use $crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};

                if $crate::syscall::is_bypass() {
                    return self.inner.$syscall($fd, $($arg, )*);
                }

                if let Ok(arc) = $crate::io::EventLoops::$syscall($fd, $($arg, )*) {
                    if let Some(co) = SchedulableCoroutine::current() {
                        if let CoroutineState::Syscall((), syscall, SyscallState::Executing) = co.state()
                        {
                            let new_state = SyscallState::Suspend(
                                $crate::common::now()
                                    .saturating_add($crate::common::fd_info::recv_time_limit($fd))
                            );
                            if co.syscall((), syscall, new_state).is_err() {
                                $crate::error!(
                                    "{} change to syscall {} {} failed !",
                                    co.name(), syscall, new_state
                                );
                            }
                        }
                    }
                    if let Some(suspender) = SchedulableSuspender::current() {
                        suspender.suspend();
                        //回来的时候，系统调用已经执行完了
                    }
                    if let Some(co) = SchedulableCoroutine::current() {
                        if let CoroutineState::Syscall((), syscall, syscall_state) = co.state() {
                            match syscall_state {
                                SyscallState::Timeout => {
                                    $crate::syscall::set_errno(
                                        windows_sys::Win32::Networking::WinSock::WSAETIMEDOUT
                                            .try_into()
                                            .expect("errno overflow"),
                                    );
                                    return <$result>::try_from(-1)
                                        .unwrap_or_else(|_| <$result>::MAX);
                                }
                                SyscallState::Callback => {
                                    let new_state = SyscallState::Executing;
                                    if co.syscall((), syscall, new_state).is_err() {
                                        $crate::error!(
                                            "{} change to syscall {} {} failed !",
                                            co.name(), syscall, new_state
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    let (lock, cvar) = &*arc;
                    let syscall_result = cvar
                        .wait_while(lock.lock().expect("lock failed"),
                            |&mut result| result.is_none()
                        )
                        .expect("lock failed")
                        .expect("no syscall result");
                    if syscall_result < 0 {
                        $crate::syscall::set_errno((-syscall_result).try_into().expect("errno overflow"));
                        return <$result>::try_from(-1).unwrap_or_else(|_| <$result>::MAX);
                    }
                    return <$result>::try_from(syscall_result).expect("overflow");
                }
                self.inner.$syscall($fd, $($arg, )*)
            }
        }
    }
}

#[allow(unused_macros)]
macro_rules! impl_iocp_write {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident($fd: ident : $fd_type: ty, $($arg: ident : $arg_type: ty),*) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        #[cfg(all(windows, feature = "iocp"))]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        #[cfg(all(windows, feature = "iocp"))]
        impl<I: $trait_name> $trait_name for $struct_name<I> {
            extern "system" fn $syscall(
                &self,
                $fd: $fd_type,
                $($arg: $arg_type),*
            ) -> $result {
                use $crate::common::constants::{CoroutineState, SyscallState};
                use $crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};

                if $crate::syscall::is_bypass() {
                    return self.inner.$syscall($fd, $($arg, )*);
                }

                if let Ok(arc) = $crate::io::EventLoops::$syscall($fd, $($arg, )*) {
                    if let Some(co) = SchedulableCoroutine::current() {
                        if let CoroutineState::Syscall((), syscall, SyscallState::Executing) = co.state()
                        {
                            let new_state = SyscallState::Suspend(
                                $crate::common::now()
                                    .saturating_add($crate::common::fd_info::send_time_limit($fd))
                            );
                            if co.syscall((), syscall, new_state).is_err() {
                                $crate::error!(
                                    "{} change to syscall {} {} failed !",
                                    co.name(), syscall, new_state
                                );
                            }
                        }
                    }
                    if let Some(suspender) = SchedulableSuspender::current() {
                        suspender.suspend();
                        //回来的时候，系统调用已经执行完了
                    }
                    if let Some(co) = SchedulableCoroutine::current() {
                        if let CoroutineState::Syscall((), syscall, syscall_state) = co.state() {
                            match syscall_state {
                                SyscallState::Timeout => {
                                    $crate::syscall::set_errno(
                                        windows_sys::Win32::Networking::WinSock::WSAETIMEDOUT
                                            .try_into()
                                            .expect("errno overflow"),
                                    );
                                    return <$result>::try_from(-1)
                                        .unwrap_or_else(|_| <$result>::MAX);
                                }
                                SyscallState::Callback => {
                                    let new_state = SyscallState::Executing;
                                    if co.syscall((), syscall, new_state).is_err() {
                                        $crate::error!(
                                            "{} change to syscall {} {} failed !",
                                            co.name(), syscall, new_state
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    let (lock, cvar) = &*arc;
                    let syscall_result = cvar
                        .wait_while(lock.lock().expect("lock failed"),
                            |&mut result| result.is_none()
                        )
                        .expect("lock failed")
                        .expect("no syscall result");
                    if syscall_result < 0 {
                        $crate::syscall::set_errno((-syscall_result).try_into().expect("errno overflow"));
                        return <$result>::try_from(-1).unwrap_or_else(|_| <$result>::MAX);
                    }
                    return <$result>::try_from(syscall_result).expect("overflow");
                }
                self.inner.$syscall($fd, $($arg, )*)
            }
        }
    }
}

macro_rules! impl_nio_read {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident($fd: ident : $fd_type: ty, $($arg: ident : $arg_type: ty),*) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            extern "system" fn $syscall(
                &self,
                $fd: $fd_type,
                $($arg: $arg_type),*
            ) -> $result {
                if $crate::syscall::is_bypass() || !$crate::common::fd_info::is_socket($fd)
                {
                    return self.inner.$syscall($fd, $($arg, )*);
                }
                let blocking = $crate::common::fd_info::is_blocking($fd);
                if blocking {
                    $crate::common::fd_info::set_non_blocking($fd);
                }
                let start_time = $crate::common::now();
                let mut left_time = $crate::common::fd_info::recv_time_limit($fd);
                let mut r = windows_sys::Win32::Networking::WinSock::INVALID_SOCKET;
                while left_time > 0 {
                    r = self.inner.$syscall($fd, $($arg, )*);
                    if r != windows_sys::Win32::Networking::WinSock::INVALID_SOCKET {
                        $crate::syscall::reset_errno();
                        break;
                    }
                    let error_kind = std::io::Error::last_os_error().kind();
                    if error_kind == std::io::ErrorKind::WouldBlock {
                        //wait read event
                        left_time = start_time
                            .saturating_add($crate::common::fd_info::recv_time_limit($fd))
                            .saturating_sub($crate::common::now());
                        let wait_time = std::time::Duration::from_nanos(left_time)
                            .min($crate::common::constants::SLICE);
                        if $crate::io::EventLoops::wait_read_event(
                            $fd.try_into().expect("overflow"),
                            Some(wait_time),
                        ).is_err() {
                            break;
                        }
                    } else if error_kind != std::io::ErrorKind::Interrupted {
                        break;
                    }
                }
                if blocking {
                    let saved = std::io::Error::last_os_error();
                    $crate::common::fd_info::set_blocking($fd);
                    if r == windows_sys::Win32::Networking::WinSock::INVALID_SOCKET {
                        if let Some(e) = saved.raw_os_error() {
                            $crate::syscall::set_errno(
                                u32::try_from(e).unwrap_or_default()
                            );
                        }
                    }
                }
                r
            }
        }
    }
}

macro_rules! impl_nio_read_buf {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident(
            $fd: ident : $fd_type: ty,
            $buf: ident : $buf_type: ty,
            $len: ident : $len_type: ty
            $(, $($arg: ident : $arg_type: ty),*)?
        ) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            extern "system" fn $syscall(
                &self,
                $fd: $fd_type,
                $buf: $buf_type,
                $len: $len_type
                $(, $($arg: $arg_type),*)?
            ) -> $result {
                if $crate::syscall::is_bypass() || !$crate::common::fd_info::is_socket($fd)
                {
                    return self.inner.$syscall($fd, $buf, $len, $($($arg, )*)?);
                }
                let blocking = $crate::common::fd_info::is_blocking($fd);
                if blocking {
                    $crate::common::fd_info::set_non_blocking($fd);
                }
                let start_time = $crate::common::now();
                let mut left_time = $crate::common::fd_info::recv_time_limit($fd);
                let mut received = 0;
                let mut r = windows_sys::Win32::Networking::WinSock::SOCKET_ERROR;
                while received < $len && left_time > 0 {
                    r = self.inner.$syscall(
                        $fd,
                        ($buf as usize + usize::try_from(received).expect("overflow")) as windows_sys::core::PSTR,
                        $len - received,
                        $($($arg, )*)?
                    );
                    if r != windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                        $crate::syscall::reset_errno();
                        received += r;
                        if received >= $len || r == 0 {
                            r = received;
                            break;
                        }
                    }
                    let error_kind = std::io::Error::last_os_error().kind();
                    if error_kind == std::io::ErrorKind::WouldBlock {
                        //wait read event
                        left_time = start_time
                            .saturating_add($crate::common::fd_info::recv_time_limit($fd))
                            .saturating_sub($crate::common::now());
                        let wait_time = std::time::Duration::from_nanos(left_time)
                            .min($crate::common::constants::SLICE);
                        if $crate::io::EventLoops::wait_read_event(
                            $fd.try_into().expect("overflow"),
                            Some(wait_time),
                        ).is_err() {
                            r = received;
                            break;
                        }
                    } else if error_kind != std::io::ErrorKind::Interrupted {
                        break;
                    }
                }
                if blocking {
                    let saved = std::io::Error::last_os_error();
                    $crate::common::fd_info::set_blocking($fd);
                    if r == windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                        if let Some(e) = saved.raw_os_error() {
                            $crate::syscall::set_errno(
                                u32::try_from(e).unwrap_or_default()
                            );
                        }
                    }
                }
                r
            }
        }
    }
}

macro_rules! impl_nio_read_iovec {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident(
            $fd: ident : $fd_type: ty,
            $iov: ident : $iov_type: ty,
            $iovcnt: ident : $iovcnt_type: ty,
            $recvd: ident : $recvd_type: ty,
            $($arg: ident : $arg_type: ty),*
        ) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            #[allow(clippy::too_many_lines)]
            extern "system" fn $syscall(
                &self,
                $fd: $fd_type,
                $iov: $iov_type,
                $iovcnt: $iovcnt_type,
                $recvd: $recvd_type,
                $($arg: $arg_type),*
            ) -> $result {
                if $crate::syscall::is_bypass() || !$crate::common::fd_info::is_socket($fd)
                {
                    return self.inner.$syscall($fd, $iov, $iovcnt, $recvd, $($arg, )*);
                }
                let blocking = $crate::common::fd_info::is_blocking($fd);
                if blocking {
                    $crate::common::fd_info::set_non_blocking($fd);
                }
                let start_time = $crate::common::now();
                let mut left_time = $crate::common::fd_info::recv_time_limit($fd);
                let vec = unsafe {
                    Vec::from_raw_parts(
                        $iov.cast_mut(),
                        $iovcnt.try_into().expect("overflow"),
                        $iovcnt.try_into().expect("overflow"),
                    )
                };
                let mut length = 0;
                let mut received = 0usize;
                let mut r = windows_sys::Win32::Networking::WinSock::SOCKET_ERROR;
                let mut index = 0;
                for iovec in &vec {
                    let stage = length;
                    let mut offset = received.saturating_sub(stage);
                    length += iovec.len as usize;
                    if received > length {
                        index += 1;
                        continue;
                    }
                    let mut arg = Vec::new();
                    for i in vec.iter().skip(index) {
                        arg.push(*i);
                    }
                    while received < length && left_time > 0 {
                        // Assuming len is 4, but only 1 is read, at this point we should continue trying to fill the current WSABUF
                        if 0 != offset {
                            arg[0] = windows_sys::Win32::Networking::WinSock::WSABUF {
                                buf: (arg[0].buf as usize + offset) as windows_sys::core::PSTR,
                                len: arg[0].len - u32::try_from(offset).expect("overflow"),
                            };
                        }
                        r = self.inner.$syscall(
                            $fd,
                            arg.as_ptr(),
                            std::ffi::c_uint::try_from(arg.len()).unwrap_or_else(|_| {
                                panic!("{} iovcnt overflow", $crate::common::constants::SyscallName::$syscall)
                            }),
                            $recvd,
                            $($arg, )*
                        );
                        if r != windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                            $crate::syscall::reset_errno();
                            received += unsafe{ usize::try_from(*$recvd).expect("overflow") };
                            if received >= length {
                                r = 0;
                                unsafe{ $recvd.write(received.try_into().expect("overflow")) };
                                break;
                            }
                            offset = received.saturating_sub(stage);
                        }
                        let error_kind = std::io::Error::last_os_error().kind();
                        if error_kind == std::io::ErrorKind::WouldBlock {
                            //wait read event
                            left_time = start_time
                                .saturating_add($crate::common::fd_info::recv_time_limit($fd))
                                .saturating_sub($crate::common::now());
                            let wait_time = std::time::Duration::from_nanos(left_time)
                                .min($crate::common::constants::SLICE);
                            if $crate::io::EventLoops::wait_read_event(
                                $fd.try_into().expect("overflow"),
                                Some(wait_time)
                            ).is_err() {
                                r = 0;
                                unsafe{ $recvd.write(received.try_into().expect("overflow")) };
                                std::mem::forget(vec);
                                if blocking {
                                    $crate::common::fd_info::set_blocking($fd);
                                }
                                return r;
                            }
                        } else if error_kind != std::io::ErrorKind::Interrupted {
                            std::mem::forget(vec);
                            if blocking {
                                let saved = std::io::Error::last_os_error();
                                $crate::common::fd_info::set_blocking($fd);
                                if r == windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                                    if let Some(e) = saved.raw_os_error() {
                                        $crate::syscall::set_errno(
                                            u32::try_from(e).unwrap_or_default()
                                        );
                                    }
                                }
                            }
                            return r;
                        }
                    }
                    if received >= length {
                        index += 1;
                    }
                }
                std::mem::forget(vec);
                if blocking {
                    let saved = std::io::Error::last_os_error();
                    $crate::common::fd_info::set_blocking($fd);
                    if r == windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                        if let Some(e) = saved.raw_os_error() {
                            $crate::syscall::set_errno(
                                u32::try_from(e).unwrap_or_default()
                            );
                        }
                    }
                }
                r
            }
        }
    }
}

macro_rules! impl_nio_write_buf {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident(
            $fd: ident : $fd_type: ty,
            $buf: ident : $buf_type: ty,
            $len: ident : $len_type: ty
            $(, $($arg: ident : $arg_type: ty),*)?
        ) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            extern "system" fn $syscall(
                &self,
                $fd: $fd_type,
                $buf: $buf_type,
                $len: $len_type
                $(, $($arg: $arg_type),*)?
            ) -> $result {
                if $crate::syscall::is_bypass() || !$crate::common::fd_info::is_socket($fd)
                {
                    return self.inner.$syscall($fd, $buf, $len, $($($arg, )*)?);
                }
                let blocking = $crate::common::fd_info::is_blocking($fd);
                if blocking {
                    $crate::common::fd_info::set_non_blocking($fd);
                }
                let start_time = $crate::common::now();
                let mut left_time = $crate::common::fd_info::send_time_limit($fd);
                let mut sent = 0;
                let mut r = windows_sys::Win32::Networking::WinSock::SOCKET_ERROR;
                while sent < $len && left_time > 0 {
                    r = self.inner.$syscall(
                        $fd,
                        ($buf as usize + usize::try_from(sent).expect("overflow")) as windows_sys::core::PSTR,
                        $len - sent,
                        $($($arg, )*)?
                    );
                    if r != windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                        $crate::syscall::reset_errno();
                        sent += r;
                        if sent >= $len {
                            r = sent;
                            break;
                        }
                    }
                    let error_kind = std::io::Error::last_os_error().kind();
                    if error_kind == std::io::ErrorKind::WouldBlock {
                        //wait write event
                        left_time = start_time
                            .saturating_add($crate::common::fd_info::send_time_limit($fd))
                            .saturating_sub($crate::common::now());
                        let wait_time = std::time::Duration::from_nanos(left_time)
                            .min($crate::common::constants::SLICE);
                        if $crate::io::EventLoops::wait_write_event(
                            $fd.try_into().expect("overflow"),
                            Some(wait_time),
                        ).is_err() {
                            r = sent;
                            break;
                        }
                    } else if error_kind != std::io::ErrorKind::Interrupted {
                        break;
                    }
                }
                if blocking {
                    let saved = std::io::Error::last_os_error();
                    $crate::common::fd_info::set_blocking($fd);
                    if r == windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                        if let Some(e) = saved.raw_os_error() {
                            $crate::syscall::set_errno(
                                u32::try_from(e).unwrap_or_default()
                            );
                        }
                    }
                }
                r
            }
        }
    }
}

macro_rules! impl_nio_write_iovec {
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident(
            $fd: ident : $fd_type: ty,
            $iov: ident : $iov_type: ty,
            $iovcnt: ident : $iovcnt_type: ty,
            $sent: ident : $sent_type: ty,
            $($arg: ident : $arg_type: ty),*
        ) -> $result: ty ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            #[allow(clippy::too_many_lines)]
            extern "system" fn $syscall(
                &self,
                $fd: $fd_type,
                $iov: $iov_type,
                $iovcnt: $iovcnt_type,
                $sent: $sent_type,
                $($arg: $arg_type),*
            ) -> $result {
                if $crate::syscall::is_bypass() || !$crate::common::fd_info::is_socket($fd)
                {
                    return self.inner.$syscall($fd, $iov, $iovcnt, $sent, $($arg, )*);
                }
                let blocking = $crate::common::fd_info::is_blocking($fd);
                if blocking {
                    $crate::common::fd_info::set_non_blocking($fd);
                }
                let start_time = $crate::common::now();
                let mut left_time = $crate::common::fd_info::send_time_limit($fd);
                let vec = unsafe {
                    Vec::from_raw_parts(
                        $iov.cast_mut(),
                        $iovcnt.try_into().expect("overflow"),
                        $iovcnt.try_into().expect("overflow"),
                    )
                };
                let mut length = 0;
                let mut sent = 0usize;
                let mut r = windows_sys::Win32::Networking::WinSock::SOCKET_ERROR;
                let mut index = 0;
                for iovec in &vec {
                    let stage = length;
                    let mut offset = sent.saturating_sub(stage);
                    length += iovec.len as usize;
                    if sent > length {
                        index += 1;
                        continue;
                    }
                    let mut arg = Vec::new();
                    for i in vec.iter().skip(index) {
                        arg.push(*i);
                    }
                    while sent < length && left_time > 0 {
                        if 0 != offset {
                            arg[0] = windows_sys::Win32::Networking::WinSock::WSABUF {
                                buf: (arg[0].buf as usize + offset) as windows_sys::core::PSTR,
                                len: arg[0].len - u32::try_from(offset).expect("overflow"),
                            };
                        }
                        r = self.inner.$syscall(
                            $fd,
                            arg.as_ptr(),
                            std::ffi::c_uint::try_from(arg.len()).unwrap_or_else(|_| {
                                panic!("{} iovcnt overflow", $crate::common::constants::SyscallName::$syscall)
                            }),
                            $sent,
                            $($arg, )*
                        );
                        if r != windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                            $crate::syscall::reset_errno();
                            sent += unsafe{ usize::try_from(*$sent).expect("overflow")};
                            if sent >= length {
                                r = 0;
                                unsafe{ $sent.write(sent.try_into().expect("overflow")) };
                                break;
                            }
                            offset = sent.saturating_sub(stage);
                        }
                        let error_kind = std::io::Error::last_os_error().kind();
                        if error_kind == std::io::ErrorKind::WouldBlock {
                            //wait write event
                            left_time = start_time
                                .saturating_add($crate::common::fd_info::send_time_limit($fd))
                                .saturating_sub($crate::common::now());
                            let wait_time = std::time::Duration::from_nanos(left_time)
                                .min($crate::common::constants::SLICE);
                            if $crate::io::EventLoops::wait_write_event(
                                $fd.try_into().expect("overflow"),
                                Some(wait_time)
                            ).is_err() {
                                r = 0;
                                unsafe{ $sent.write(sent.try_into().expect("overflow")) };
                                std::mem::forget(vec);
                                if blocking {
                                    $crate::common::fd_info::set_blocking($fd);
                                }
                                return r;
                            }
                        } else if error_kind != std::io::ErrorKind::Interrupted {
                            std::mem::forget(vec);
                            if blocking {
                                let saved = std::io::Error::last_os_error();
                                $crate::common::fd_info::set_blocking($fd);
                                if r == windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                                    if let Some(e) = saved.raw_os_error() {
                                        $crate::syscall::set_errno(
                                            u32::try_from(e).unwrap_or_default()
                                        );
                                    }
                                }
                            }
                            return r;
                        }
                    }
                    if sent >= length {
                        index += 1;
                    }
                }
                std::mem::forget(vec);
                if blocking {
                    let saved = std::io::Error::last_os_error();
                    $crate::common::fd_info::set_blocking($fd);
                    if r == windows_sys::Win32::Networking::WinSock::SOCKET_ERROR {
                        if let Some(e) = saved.raw_os_error() {
                            $crate::syscall::set_errno(
                                u32::try_from(e).unwrap_or_default()
                            );
                        }
                    }
                }
                r
            }
        }
    }
}

macro_rules! impl_raw {
    (
        $struct_name: ident, $trait_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Copy, Clone, Default)]
        struct $struct_name {}

        impl $trait_name for $struct_name {
            extern "system" fn $syscall(
                &self,
                $($arg: $arg_type),*
            ) -> $result {
                // Invoke the original entry point resolved once in
                // `constants::windows` — the minhook trampoline registered by
                // open-coroutine-hook, or the direct import when unhooked.
                unsafe { (*$crate::common::constants::windows::$syscall)($($arg),*) }
            }
        }
    }
}

syscall_mod!(
    Sleep;
    WSAAccept;
    closesocket;
    WSARecv;
    WSASend;
    WSASocketW;
    WSASocketA;
    WSAJoinLeaf;
    WSAPoll;
    setsockopt;
    accept;
    ioctlsocket;
    listen;
    recv;
    send;
    shutdown;
    socket;
    connect;
    select;
    CreateFileW;
    SetFilePointerEx;
    WaitOnAddress
);

pub extern "system" fn reset_errno() {
    set_errno(0);
}

pub extern "system" fn set_errno(errno: windows_sys::Win32::Foundation::WIN32_ERROR) {
    unsafe { windows_sys::Win32::Foundation::SetLastError(errno) }
}
