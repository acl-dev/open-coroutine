use crate::common::constants::{CoroutineState, SyscallName, SyscallState};
use crate::common::event::{self, Event, EventKind, StateTag};
use crate::common::now;
use crate::coroutine::Coroutine;
use crate::coroutine::listener::Listener;
use crate::{error, info};
use std::fmt::Debug;
use std::io::Error;

fn state_parts<Y, R>(state: &CoroutineState<Y, R>) -> (EventKind, StateTag) {
    match state {
        CoroutineState::Ready => (EventKind::READY, StateTag::Ready),
        CoroutineState::Running => (EventKind::RUNNING, StateTag::Running),
        CoroutineState::Suspend(_, _) => (EventKind::SUSPEND, StateTag::Suspend),
        CoroutineState::Syscall(_, _, syscall_state) => {
            (EventKind::SYSCALL, StateTag::Syscall(*syscall_state))
        }
        CoroutineState::Canceled => (EventKind::CANCELED, StateTag::Canceled),
        CoroutineState::Complete(_) => (EventKind::COMPLETE, StateTag::Complete),
        CoroutineState::Error(_) => (EventKind::ERROR, StateTag::Error),
    }
}

impl<Param, Yield, Return> Coroutine<'_, Param, Yield, Return>
where
    Yield: Debug + Copy + Eq,
    Return: Debug + Copy + Eq,
{
    /// Returns the previous state of this `StateCoroutine`.
    /// Note: user should not use this method.
    fn change_state(
        &self,
        new_state: CoroutineState<Yield, Return>,
    ) -> CoroutineState<Yield, Return> {
        let old_state = self.state.replace(new_state);
        self.on_state_changed(self, old_state, new_state);
        if let CoroutineState::Error(_) = new_state {
            error!("{} {:?}->{:?}", self.name(), old_state, new_state);
        } else {
            info!("{} {:?}->{:?}", self.name(), old_state, new_state);
        }
        let (kind, new_tag) = state_parts(&new_state);
        let (_, old_tag) = state_parts(&old_state);
        if let Err(err) = event::publish(Event {
            kind,
            co_id: self.id,
            old: old_tag,
            new: new_tag,
            local: &self.local,
            owner_id: event::owner_id(&self.local),
            executor_id: 0,
            executor_ctx: std::ptr::null(),
        }) {
            error!("{} publish event failed: {err}", self.name());
        }
        old_state
    }

    /// suspend -> ready
    ///
    /// # Errors
    /// if change state fails.
    pub(crate) fn ready(&self) -> std::io::Result<()> {
        let current = self.state();
        match current {
            CoroutineState::Ready => return Ok(()),
            CoroutineState::Suspend(_, timestamp) if timestamp <= now() => {
                let new_state = CoroutineState::Ready;
                let old_state = self.change_state(new_state);
                self.on_ready(self, old_state);
                return Ok(());
            }
            _ => {}
        }
        Err(Error::other(format!(
            "{} unexpected {current}->{:?}",
            self.name(),
            CoroutineState::<Yield, Return>::Ready
        )))
    }

    /// ready -> running
    /// syscall -> running
    ///
    /// below just for test
    /// suspend -> running
    ///
    /// # Errors
    /// if change state fails.
    pub fn running(&self) -> std::io::Result<()> {
        let current = self.state();
        match current {
            CoroutineState::Running => return Ok(()),
            CoroutineState::Ready | CoroutineState::Syscall(_, _, SyscallState::Executing) => {
                let new_state = CoroutineState::Running;
                let old_state = self.change_state(new_state);
                self.on_running(self, old_state);
                return Ok(());
            }
            // #[cfg(test)] preemptive.rs use this
            CoroutineState::Suspend(_, timestamp) if timestamp <= now() => {
                let new_state = CoroutineState::Running;
                let old_state = self.change_state(new_state);
                self.on_running(self, old_state);
                return Ok(());
            }
            CoroutineState::Syscall(_, _, SyscallState::Callback | SyscallState::Timeout) => {
                return Ok(());
            }
            _ => {}
        }
        Err(Error::other(format!(
            "{} unexpected {current}->{:?}",
            self.name(),
            CoroutineState::<Yield, Return>::Running
        )))
    }

    /// running -> suspend
    ///
    /// # Errors
    /// if change state fails.
    pub(super) fn suspend(&self, val: Yield, timestamp: u64) -> std::io::Result<()> {
        let current = self.state();
        if CoroutineState::Running == current {
            let new_state = CoroutineState::Suspend(val, timestamp);
            let old_state = self.change_state(new_state);
            self.on_suspend(self, old_state);
            return Ok(());
        }
        Err(Error::other(format!(
            "{} unexpected {current}->{:?}",
            self.name(),
            CoroutineState::<Yield, Return>::Suspend(val, timestamp)
        )))
    }

    /// running -> syscall
    /// inner: syscall -> syscall
    ///
    /// # Errors
    /// if change state fails.
    pub fn syscall(
        &self,
        val: Yield,
        syscall_name: SyscallName,
        syscall_state: SyscallState,
    ) -> std::io::Result<()> {
        let current = self.state();
        match current {
            CoroutineState::Running => {
                let new_state = CoroutineState::Syscall(val, syscall_name, syscall_state);
                let old_state = self.change_state(new_state);
                self.on_syscall(self, old_state);
                return Ok(());
            }
            CoroutineState::Syscall(_, original_syscall, _) if original_syscall == syscall_name => {
                let new_state = CoroutineState::Syscall(val, syscall_name, syscall_state);
                let old_state = self.change_state(new_state);
                self.on_syscall(self, old_state);
                return Ok(());
            }
            _ => {}
        }
        Err(Error::other(format!(
            "{} unexpected {current}->{:?}",
            self.name(),
            CoroutineState::<Yield, Return>::Syscall(val, syscall_name, syscall_state)
        )))
    }

    /// running -> cancel
    ///
    /// # Errors
    /// if change state fails.
    pub(super) fn cancel(&self) -> std::io::Result<()> {
        let current = self.state();
        if CoroutineState::Running == current {
            let new_state = CoroutineState::Canceled;
            let old_state = self.change_state(new_state);
            self.on_cancel(self, old_state);
            return Ok(());
        }
        Err(Error::other(format!(
            "{} unexpected {current}->{:?}",
            self.name(),
            CoroutineState::<Yield, Return>::Canceled
        )))
    }

    /// running -> complete
    ///
    /// # Errors
    /// if change state fails.
    pub(super) fn complete(&self, val: Return) -> std::io::Result<()> {
        let current = self.state();
        if CoroutineState::Running == current {
            let new_state = CoroutineState::Complete(val);
            let old_state = self.change_state(new_state);
            self.on_complete(self, old_state, val);
            return Ok(());
        }
        Err(Error::other(format!(
            "{} unexpected {current}->{:?}",
            self.name(),
            CoroutineState::<Yield, Return>::Complete(val)
        )))
    }

    /// running -> error
    ///
    /// # Errors
    /// if change state fails.
    pub(super) fn error(&self, msg: &'static str) -> std::io::Result<()> {
        let current = self.state();
        if CoroutineState::Running == current {
            let new_state = CoroutineState::Error(msg);
            let old_state = self.change_state(new_state);
            self.on_error(self, old_state, msg);
            return Ok(());
        }
        Err(Error::other(format!(
            "{} unexpected {current}->{:?}",
            self.name(),
            CoroutineState::<Yield, Return>::Error(msg)
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coroutine::suspender::Suspender;

    #[test]
    fn test_ready() -> std::io::Result<()> {
        let co = co!(|_: &Suspender<(), ()>, ()| {})?;
        assert_eq!(CoroutineState::Ready, co.state());
        co.ready()?;
        assert_eq!(CoroutineState::Ready, co.state());
        co.running()?;
        co.suspend((), u64::MAX)?;
        assert_eq!(CoroutineState::Suspend((), u64::MAX), co.state());
        assert!(co.ready().is_err());
        Ok(())
    }

    #[test]
    fn test_running() -> std::io::Result<()> {
        let co = co!(|_: &Suspender<(), ()>, ()| {})?;
        assert_eq!(CoroutineState::Ready, co.state());
        co.running()?;
        co.running()?;
        co.complete(())?;
        assert_eq!(CoroutineState::Complete(()), co.state());
        assert!(co.running().is_err());
        Ok(())
    }

    #[test]
    fn test_suspend() -> std::io::Result<()> {
        let mut co = co!(|_: &Suspender<(), ()>, ()| {})?;
        assert_eq!(CoroutineState::Ready, co.state());
        co.running()?;
        co.suspend((), u64::MAX)?;
        assert_eq!(CoroutineState::Suspend((), u64::MAX), co.state());
        assert!(co.resume().is_err());
        assert!(co.suspend((), u64::MAX).is_err());
        Ok(())
    }

    #[test]
    fn test_syscall() -> std::io::Result<()> {
        let co = co!(|_: &Suspender<(), ()>, ()| {})?;
        assert_eq!(CoroutineState::Ready, co.state());
        co.running()?;
        co.syscall((), SyscallName::nanosleep, SyscallState::Executing)?;
        assert_eq!(
            CoroutineState::Syscall((), SyscallName::nanosleep, SyscallState::Executing),
            co.state()
        );
        assert!(
            co.syscall((), SyscallName::sleep, SyscallState::Executing)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn test_complete() -> std::io::Result<()> {
        let co = co!(|_: &Suspender<(), ()>, ()| {})?;
        assert_eq!(CoroutineState::Ready, co.state());
        co.running()?;
        co.complete(())?;
        assert_eq!(CoroutineState::Complete(()), co.state());
        assert!(co.complete(()).is_err());
        Ok(())
    }

    #[test]
    fn test_error() -> std::io::Result<()> {
        let co = co!(|_: &Suspender<(), ()>, ()| {})?;
        assert_eq!(CoroutineState::Ready, co.state());
        co.running()?;
        co.error("test error, ignore it")?;
        assert_eq!(CoroutineState::Error("test error, ignore it"), co.state());
        assert!(co.error("abc").is_err());
        Ok(())
    }
}
