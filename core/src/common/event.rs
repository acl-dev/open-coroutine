//! Synchronous, single-thread-per-scheduler event bus with `kind/co_id` filters,
//! subscription-time cycle detection and a runtime cycle breaker.
//!
//! The bus is owned by a `Scheduler` and is only touched on that scheduler's
//! thread. Events are published synchronously from `Coroutine::change_state`
//! through a thread-local current-bus pointer installed for the duration of a
//! schedule step.
#![allow(dead_code)]

use crate::common::constants::SyscallState;
use crate::coroutine::local::CoroutineLocal;
use std::cell::{Cell, RefCell};
use std::fmt::{Debug, Formatter};
use std::io::Error;
use std::marker::PhantomData;
use std::ops::{BitAnd, BitOr};
use std::sync::atomic::{AtomicU64, Ordering};

/// Coroutine-local key holding the owning pool/scheduler token (`u64`).
pub(crate) const OWNER_TOKEN_KEY: &str = "open_coroutine_owner_token";
/// Coroutine-local key holding the current executor scheduler token
/// (`Cell<u64>`).
pub(crate) const EXEC_CTX_KEY: &str = "open_coroutine_exec_ctx";

static NEXT_BUS_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_SUBSCRIPTION_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Event kind bit flags. One bit per concrete event kind; masks combine bits.
#[repr(transparent)]
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default)]
pub(crate) struct EventKind(u32);

#[allow(dead_code)]
impl EventKind {
    pub(crate) const NONE: Self = Self(0);
    pub(crate) const READY: Self = Self(1 << 0);
    pub(crate) const RUNNING: Self = Self(1 << 1);
    pub(crate) const SUSPEND: Self = Self(1 << 2);
    pub(crate) const SYSCALL: Self = Self(1 << 3);
    pub(crate) const CANCELED: Self = Self(1 << 4);
    pub(crate) const COMPLETE: Self = Self(1 << 5);
    pub(crate) const ERROR: Self = Self(1 << 6);
    pub(crate) const ALL: Self = Self((1 << 7) - 1);

    pub(crate) const fn bits(self) -> u32 {
        self.0
    }

    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub(crate) const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    const fn is_subset_of(self, other: Self) -> bool {
        (self.0 & !other.0) == 0
    }

    const fn from_bit(bit: usize) -> Self {
        Self(1 << bit)
    }
}

impl BitAnd for EventKind {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitOr for EventKind {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

const KIND_BITS: usize = u32::BITS as usize;

fn bit_indices(mask: EventKind) -> impl Iterator<Item = usize> {
    (0..KIND_BITS).filter(move |bit| (mask.0 & (1 << bit)) != 0)
}

/// Compact state tag carried in events (avoids `CoroutineState<Y, R>` generics).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub(crate) enum StateTag {
    Ready,
    Running,
    Suspend,
    Syscall(SyscallState),
    Canceled,
    Complete,
    Error,
}

/// Filter for a subscriber: kind mask first, then exact `co_id` match.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub(crate) enum CoIdFilter {
    Any,
    Exact(u64),
}

impl CoIdFilter {
    fn matches(self, co_id: u64) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(expected) => co_id == expected,
        }
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub(crate) struct Filter {
    pub(crate) kind_mask: EventKind,
    pub(crate) co_id: CoIdFilter,
}

impl Filter {
    pub(crate) const fn new(kind_mask: EventKind, co_id: CoIdFilter) -> Self {
        Self { kind_mask, co_id }
    }

    fn matches(&self, event: &Event<'_, '_>) -> bool {
        if !self.kind_mask.intersects(event.kind) {
            return false;
        }
        self.co_id.matches(event.co_id)
    }
}

/// Event passed to subscribers. `executor_id`/`executor_ctx` are filled by
/// the publishing bus.
#[derive(Debug)]
pub(crate) struct Event<'a, 'c> {
    pub(crate) kind: EventKind,
    pub(crate) co_id: u64,
    pub(crate) old: StateTag,
    pub(crate) new: StateTag,
    pub(crate) local: &'a CoroutineLocal<'c>,
    pub(crate) owner_id: u64,
    pub(crate) executor_id: u64,
    pub(crate) executor_ctx: *const (),
}

pub(crate) trait Subscriber: Debug {
    fn on_event(&self, event: &Event<'_, '_>);

    /// Bitmask of event kinds this subscriber may publish synchronously from
    /// `on_event`. `EventKind::NONE` means it never publishes.
    fn produces(&self) -> EventKind {
        EventKind::NONE
    }
}

#[derive(Debug)]
pub(crate) enum EventBusError {
    SubscriptionCycle { from: EventKind, to: EventKind },
    ReentrantPublish { kind: EventKind, co_id: u64 },
    InvalidFilter { reason: &'static str },
}

impl std::fmt::Display for EventBusError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SubscriptionCycle { from, to } => write!(
                f,
                "event subscription cycle: {:?} -> {:?}",
                from.bits(),
                to.bits()
            ),
            Self::ReentrantPublish { kind, co_id } => write!(
                f,
                "reentrant event publish: kind={} co_id={co_id}",
                kind.bits()
            ),
            Self::InvalidFilter { reason } => write!(f, "invalid event filter: {reason}"),
        }
    }
}

impl std::error::Error for EventBusError {}

fn bus_error(error: EventBusError) -> Error {
    Error::other(error)
}

#[derive(Debug)]
struct Entry {
    subscriber: Box<dyn Subscriber>,
    filters: Vec<Filter>,
    produces: EventKind,
    generation: u64,
}

/// Owned subscription handle. Dropping it unregisters the subscriber; removal
/// during an active publish is deferred until the dispatch finishes.
#[derive(Debug)]
pub(crate) struct SubscriptionGuard {
    bus: *const EventBus,
    index: usize,
    generation: u64,
    _not_send: PhantomData<*const ()>,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        // SAFETY: the bus owns the subscription table and must outlive this
        // guard; the bus is single-threaded (checked by `!Send`).
        unsafe {
            (*self.bus).request_unsubscribe(self.index, self.generation);
        }
    }
}

struct PublishGuard<'a> {
    bus: &'a EventBus,
}

impl Drop for PublishGuard<'_> {
    fn drop(&mut self) {
        self.bus.publishing_depth.set(0);
        self.bus.flush_pending_removals();
    }
}

/// Per-scheduler synchronous event bus.
pub(crate) struct EventBus {
    id: u64,
    executor_id: u64,
    executor_ctx: Cell<*const ()>,
    entries: RefCell<Vec<Option<Box<Entry>>>>,
    publishing_depth: Cell<u32>,
    pending_removals: RefCell<Vec<(usize, u64)>>,
}

impl Debug for EventBus {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventBus")
            .field("id", &self.id)
            .field("executor_id", &self.executor_id)
            .field("executor_ctx", &self.executor_ctx.get())
            .field("entries", &self.entries.borrow().len())
            .field("publishing_depth", &self.publishing_depth.get())
            .field("pending_removals", &self.pending_removals.borrow().len())
            .finish()
    }
}

impl EventBus {
    pub(crate) fn new(executor_id: u64) -> Self {
        Self {
            id: NEXT_BUS_ID.fetch_add(1, Ordering::Relaxed),
            executor_id,
            executor_ctx: Cell::new(std::ptr::null()),
            entries: RefCell::new(Vec::new()),
            publishing_depth: Cell::new(0),
            pending_removals: RefCell::new(Vec::new()),
        }
    }

    pub(crate) fn executor_id(&self) -> u64 {
        self.executor_id
    }

    pub(crate) fn set_executor_ctx(&self, ctx: *const ()) {
        self.executor_ctx.set(ctx);
    }

    /// Registers a subscriber. Fails when filters are invalid or the declared
    /// produces/listens edges would introduce a cycle.
    pub(crate) fn subscribe(
        &mut self,
        subscriber: Box<dyn Subscriber>,
        filters: &[Filter],
    ) -> Result<SubscriptionGuard, Error> {
        if filters.is_empty() {
            return Err(bus_error(EventBusError::InvalidFilter {
                reason: "empty filter list",
            }));
        }
        for filter in filters {
            if filter.kind_mask.is_empty() {
                return Err(bus_error(EventBusError::InvalidFilter {
                    reason: "kind mask is zero",
                }));
            }
            if !filter.kind_mask.is_subset_of(EventKind::ALL) {
                return Err(bus_error(EventBusError::InvalidFilter {
                    reason: "kind mask contains unknown bits",
                }));
            }
        }
        let produces = subscriber.produces();
        if !produces.is_subset_of(EventKind::ALL) {
            return Err(bus_error(EventBusError::InvalidFilter {
                reason: "produces mask contains unknown bits",
            }));
        }
        if let Some((from, to)) = self.find_cycle_with(filters, produces) {
            return Err(bus_error(EventBusError::SubscriptionCycle { from, to }));
        }

        let generation = NEXT_SUBSCRIPTION_GENERATION.fetch_add(1, Ordering::Relaxed);
        let entry = Entry {
            subscriber,
            filters: filters.to_vec(),
            produces,
            generation,
        };
        let mut entries = self.entries.borrow_mut();
        let index = entries
            .iter()
            .position(Option::is_none)
            .unwrap_or(entries.len());
        if index == entries.len() {
            entries.push(Some(Box::new(entry)));
        } else if let Some(slot) = entries.get_mut(index) {
            *slot = Some(Box::new(entry));
        }
        drop(entries);
        Ok(SubscriptionGuard {
            bus: std::ptr::from_ref(self),
            index,
            generation,
            _not_send: PhantomData,
        })
    }

    fn find_cycle_with(
        &self,
        filters: &[Filter],
        produces: EventKind,
    ) -> Option<(EventKind, EventKind)> {
        let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); KIND_BITS];
        let entries = self.entries.borrow();
        for entry in entries.iter().flatten() {
            Self::add_edges(&mut adjacency, &entry.filters, entry.produces);
        }
        Self::add_edges(&mut adjacency, filters, produces);
        Self::find_cycle(&adjacency)
            .map(|(from, to)| (EventKind::from_bit(from), EventKind::from_bit(to)))
    }

    fn add_edges(adjacency: &mut [Vec<usize>], filters: &[Filter], produces: EventKind) {
        let produces_bits: Vec<usize> = bit_indices(produces).collect();
        for filter in filters {
            for from in bit_indices(filter.kind_mask) {
                for &to in &produces_bits {
                    if let Some(node) = adjacency.get_mut(from) {
                        node.push(to);
                    }
                }
            }
        }
    }

    fn find_cycle(adjacency: &[Vec<usize>]) -> Option<(usize, usize)> {
        fn visit(
            node: usize,
            adjacency: &[Vec<usize>],
            state: &mut [u8],
        ) -> Option<(usize, usize)> {
            if state.get(node).copied().unwrap_or(0) == 1 {
                return Some((node, node));
            }
            if let Some(slot) = state.get_mut(node) {
                *slot = 1;
            }
            for &next in adjacency.get(node).into_iter().flatten() {
                if state.get(next).copied() == Some(1) {
                    return Some((node, next));
                }
                if state.get(next).copied() == Some(0)
                    && let Some(cycle) = visit(next, adjacency, state)
                {
                    return Some(cycle);
                }
            }
            if let Some(slot) = state.get_mut(node) {
                *slot = 2;
            }
            None
        }

        let mut state = vec![0u8; adjacency.len()];
        for node in 0..adjacency.len() {
            if state.get(node).copied() == Some(0)
                && let Some(cycle) = visit(node, adjacency, &mut state)
            {
                return Some(cycle);
            }
        }
        None
    }

    fn request_unsubscribe(&self, index: usize, generation: u64) {
        if self.publishing_depth.get() > 0 {
            self.pending_removals.borrow_mut().push((index, generation));
            return;
        }
        self.remove_entry(index, generation);
    }

    fn remove_entry(&self, index: usize, generation: u64) {
        let mut entries = self.entries.borrow_mut();
        if let Some(slot) = entries.get_mut(index)
            && slot
                .as_ref()
                .is_some_and(|entry| entry.generation == generation)
        {
            *slot = None;
        }
    }

    fn flush_pending_removals(&self) {
        let removals: Vec<(usize, u64)> = std::mem::take(&mut *self.pending_removals.borrow_mut());
        for (index, generation) in removals {
            self.remove_entry(index, generation);
        }
    }

    pub(crate) fn publish(&self, mut event: Event<'_, '_>) -> Result<(), Error> {
        if self.publishing_depth.get() > 0 {
            return Err(bus_error(EventBusError::ReentrantPublish {
                kind: event.kind,
                co_id: event.co_id,
            }));
        }
        self.publishing_depth.set(1);
        let _guard = PublishGuard { bus: self };
        event.executor_id = self.executor_id;
        event.executor_ctx = self.executor_ctx.get();

        let len = self.entries.borrow().len();
        for index in 0..len {
            let entry_ptr = {
                let entries = self.entries.borrow();
                entries
                    .get(index)
                    .and_then(|slot| slot.as_deref())
                    .map(std::ptr::from_ref)
            };
            let Some(entry_ptr) = entry_ptr else {
                continue;
            };
            // SAFETY: entries are only mutated when `publishing_depth == 0`;
            // removals during dispatch are deferred, so the boxed entry stays
            // alive and stable while borrowed here.
            let entry = unsafe { &*entry_ptr };
            if !entry.filters.iter().any(|filter| filter.matches(&event)) {
                continue;
            }
            _ = crate::catch!(
                || entry.subscriber.on_event(&event),
                format!("Event subscriber {} failed without message", self.id),
                format!("EventBus {}", self.id)
            );
        }
        Ok(())
    }
}

thread_local! {
    static CURRENT_BUS: Cell<*const EventBus> = const { Cell::new(std::ptr::null()) };
}

/// Installs this bus as the thread's active event bus until the guard drops.
pub(crate) struct BusGuard {
    previous: *const EventBus,
}

impl Drop for BusGuard {
    fn drop(&mut self) {
        CURRENT_BUS.with(|cell| cell.set(self.previous));
    }
}

pub(crate) fn enter_bus(bus: &EventBus) -> BusGuard {
    let previous = CURRENT_BUS.with(|cell| cell.replace(std::ptr::from_ref(bus)));
    BusGuard { previous }
}

/// Publishes an event to the thread's active bus. Coroutines running without a
/// scheduler bus (standalone/test coroutines) simply have no subscribers.
pub(crate) fn publish(event: Event<'_, '_>) -> Result<(), Error> {
    let bus = CURRENT_BUS.with(Cell::get);
    if bus.is_null() {
        return Ok(());
    }
    // SAFETY: `BusGuard` keeps the pointer valid on this thread for the whole
    // synchronous schedule step; the bus is single-threaded and not aliased
    // mutably while publishing.
    unsafe { (&*bus).publish(event) }
}

pub(crate) fn bind_owner(local: &CoroutineLocal<'_>, owner_id: u64) {
    if local.get::<u64>(OWNER_TOKEN_KEY).is_none() {
        _ = local.put(OWNER_TOKEN_KEY, owner_id);
    }
}

pub(crate) fn bind_executor(local: &CoroutineLocal<'_>, executor_id: u64) {
    if let Some(ctx) = local.get::<Cell<u64>>(EXEC_CTX_KEY) {
        ctx.set(executor_id);
    } else {
        _ = local.put(EXEC_CTX_KEY, Cell::new(executor_id));
    }
}

pub(crate) fn owner_id(local: &CoroutineLocal<'_>) -> u64 {
    local.get::<u64>(OWNER_TOKEN_KEY).copied().unwrap_or(0)
}

pub(crate) fn executor_id(local: &CoroutineLocal<'_>) -> u64 {
    local.get::<Cell<u64>>(EXEC_CTX_KEY).map_or(0, Cell::get)
}
