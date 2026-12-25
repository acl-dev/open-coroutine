use crate::common::CondvarBlocker;
use polling::{Event, PollMode};
use std::ffi::c_int;
use std::ops::{Deref, DerefMut};
use std::os::windows::io::{BorrowedSocket, RawSocket};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub(crate) type Events = Vec<Event>;

#[allow(clippy::cast_possible_truncation)]
impl super::Interest for Event {
    fn read(token: u64) -> Self {
        Event::readable(
            ((token >> 32) as u32 ^ token as u32)
                .try_into()
                .expect("token overflow"),
        )
    }

    fn write(token: u64) -> Self {
        Event::writable(
            ((token >> 32) as u32 ^ token as u32)
                .try_into()
                .expect("token overflow"),
        )
    }

    fn read_and_write(token: u64) -> Self {
        Event::all(
            ((token >> 32) as u32 ^ token as u32)
                .try_into()
                .expect("token overflow"),
        )
    }
}

impl super::Event for Event {
    fn get_token(&self) -> u64 {
        self.key as u64
    }

    fn readable(&self) -> bool {
        self.readable
    }

    fn writable(&self) -> bool {
        self.writable
    }
}

impl super::EventIterator<Event> for Events {
    fn iterator<'a>(&'a self) -> impl Iterator<Item = &'a Event>
    where
        Event: 'a,
    {
        self.iter()
    }
}

#[repr(C)]
#[derive(Debug)]
pub(crate) struct Poller {
    waiting: AtomicBool,
    blocker: CondvarBlocker,
    inner: polling::Poller,
    events_buffer: Mutex<polling::Events>,
}

impl Poller {
    pub(crate) fn new() -> std::io::Result<Self> {
        Ok(Self {
            waiting: AtomicBool::new(false),
            blocker: CondvarBlocker::default(),
            inner: polling::Poller::new()?,
            events_buffer: Mutex::new(polling::Events::new()),
        })
    }

    fn poll_mode(&self) -> PollMode {
        if self.supports_edge() {
            PollMode::Edge
        } else {
            PollMode::Level
        }
    }

    fn borrow_socket(fd: c_int) -> BorrowedSocket<'static> {
        let raw = RawSocket::from(u32::try_from(fd).expect("overflow"));
        // the fd is a socket still registered with the poller, so it outlives the call
        unsafe { BorrowedSocket::borrow_raw(raw) }
    }
}

impl Deref for Poller {
    type Target = polling::Poller;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for Poller {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl super::Selector<Event, Event, Events> for Poller {
    fn waiting(&self) -> &AtomicBool {
        &self.waiting
    }

    fn blocker(&self) -> &CondvarBlocker {
        &self.blocker
    }

    fn do_select(&self, events: &mut Events, timeout: Option<Duration>) -> std::io::Result<()> {
        let mut buffer = self.events_buffer.lock().expect("events buffer poisoned");
        buffer.clear();
        _ = self.wait(&mut buffer, timeout)?;
        events.extend(buffer.iter());
        Ok(())
    }

    fn do_register(&self, fd: c_int, _: u64, interests: Event) -> std::io::Result<()> {
        let source = RawSocket::from(u32::try_from(fd).expect("overflow"));
        unsafe { self.add_with_mode(source, interests, self.poll_mode()) }
    }

    fn do_reregister(&self, fd: c_int, _: u64, interests: Event) -> std::io::Result<()> {
        self.modify_with_mode(Self::borrow_socket(fd), interests, self.poll_mode())
    }

    fn do_deregister(&self, fd: c_int, _: u64) -> std::io::Result<()> {
        self.delete(Self::borrow_socket(fd))
    }
}
