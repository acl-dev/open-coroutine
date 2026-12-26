//! A generic, synchronous publish/subscribe bus keyed by event type.

use dashmap::DashMap;
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::fmt::{Debug, Formatter};
use std::io::Error;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock, Weak};

/// Any owned event type that can be published on an [`EventBus`].
///
/// Events are passed by reference to subscribers on the publishing thread and
/// never stored by the bus, so they need only be `Debug + 'static`.
pub trait Event: Debug + 'static {}

impl<E> Event for E where E: Debug + 'static {}

/// Handles events of a single type `E`.
pub trait EventSubscriber<E>: Send + Sync + 'static {
    /// Called synchronously with the published event.
    fn on_event(&self, event: &E);
}

/// Decides whether an event should be delivered to a subscriber.
///
/// Implementations must be pure predicates that do not panic: `matches` runs
/// outside the subscriber panic guard so filtered-out events avoid the cost of
/// `catch_unwind`.
pub trait EventFilter<E>: Send + Sync + 'static {
    /// Returns `true` if the event should reach the subscriber.
    fn matches(&self, event: &E) -> bool;
}

impl<E, F> EventFilter<E> for F
where
    F: Fn(&E) -> bool + Send + Sync + 'static,
{
    #[inline]
    fn matches(&self, event: &E) -> bool {
        self(event)
    }
}

trait ErasedChannel: Any + Debug + Send + Sync {
    fn publish(&self, event: &dyn Any);
    fn unsubscribe(&self, id: u64);
}

struct SubscriptionEntry<E> {
    id: u64,
    filter: Option<Arc<dyn EventFilter<E>>>,
    subscriber: Arc<dyn EventSubscriber<E>>,
}

impl<E> Clone for SubscriptionEntry<E> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            filter: self.filter.clone(),
            subscriber: Arc::clone(&self.subscriber),
        }
    }
}

impl<E: Event> SubscriptionEntry<E> {
    #[inline]
    fn matches(&self, event: &E) -> bool {
        self.filter
            .as_ref()
            .is_none_or(|filter| filter.matches(event))
    }
}

struct TypedChannel<E: Event> {
    next_id: AtomicU64,
    subscriber_count: AtomicUsize,
    subscribers: RwLock<Arc<Vec<SubscriptionEntry<E>>>>,
}

impl<E: Event> Default for TypedChannel<E> {
    fn default() -> Self {
        Self {
            next_id: AtomicU64::new(0),
            subscriber_count: AtomicUsize::new(0),
            subscribers: RwLock::new(Arc::new(Vec::new())),
        }
    }
}

impl<E: Event> Debug for TypedChannel<E> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TypedChannel")
            .field("event", &std::any::type_name::<E>())
            .field("subscribers", &self.subscriber_count())
            .finish_non_exhaustive()
    }
}

impl<E: Event> TypedChannel<E> {
    fn subscribe(
        &self,
        filter: Option<Arc<dyn EventFilter<E>>>,
        subscriber: Arc<dyn EventSubscriber<E>>,
    ) -> std::io::Result<u64> {
        let id = self
            .next_id
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .map_err(|_| Error::other("event bus subscription id exhausted"))?;
        let mut guard = self
            .subscribers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::make_mut(&mut guard).push(SubscriptionEntry {
            id,
            filter,
            subscriber,
        });
        _ = self.subscriber_count.fetch_add(1, Ordering::Relaxed);
        Ok(id)
    }

    fn subscriber_count(&self) -> usize {
        self.subscriber_count.load(Ordering::Relaxed)
    }

    fn publish(&self, event: &E) {
        if 0 == self.subscriber_count() {
            return;
        }
        // Take an immutable snapshot and release the lock before invoking callbacks:
        // subscribers may subscribe, unsubscribe, or publish while being notified.
        let snapshot = {
            let guard = self
                .subscribers
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            Arc::clone(&guard)
        };
        for entry in snapshot.iter() {
            if !entry.matches(event) {
                continue;
            }
            _ = crate::catch!(
                || entry.subscriber.on_event(event),
                String::new(),
                "EventBus subscriber"
            );
        }
    }
}

impl<E: Event> ErasedChannel for TypedChannel<E> {
    fn publish(&self, event: &dyn Any) {
        if let Some(event) = event.downcast_ref::<E>() {
            self.publish(event);
        }
    }

    fn unsubscribe(&self, id: u64) {
        let mut guard = self
            .subscribers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let entries = Arc::make_mut(&mut guard);
        let before = entries.len();
        entries.retain(|entry| entry.id != id);
        let removed = before - entries.len();
        if removed > 0 {
            _ = self.subscriber_count.fetch_sub(removed, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
struct EventBusInner {
    channel_count: AtomicUsize,
    channels: DashMap<TypeId, Arc<dyn ErasedChannel>>,
    parent: OnceLock<EventBus>,
}

/// A synchronous publish/subscribe bus supporting any number of event types.
///
/// Subscribers are called in registration order within each event type. Panics
/// from a subscriber are caught and logged so that remaining subscribers and
/// the publisher keep running. Publishing on a bus also propagates the event to
/// its parent bus, if any; child-bus subscribers run before parent subscribers.
#[derive(Clone)]
pub struct EventBus {
    inner: Arc<EventBusInner>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self {
            inner: Arc::new(EventBusInner::default()),
        }
    }
}

impl Debug for EventBus {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventBus")
            .field("channels", &self.inner.channels.len())
            .field("has_parent", &self.inner.parent.get().is_some())
            .finish_non_exhaustive()
    }
}

/// Handle returned by [`EventBus::subscribe`].
///
/// The subscription stays active until [`EventSubscription::unsubscribe`] is
/// called explicitly; dropping the handle does not remove the subscriber.
#[must_use = "call unsubscribe to remove the subscription"]
pub struct EventSubscription {
    channel: Weak<dyn ErasedChannel>,
    id: u64,
}

impl Debug for EventSubscription {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventSubscription")
            .field("id", &self.id)
            .field("active", &self.channel.strong_count().gt(&0))
            .finish_non_exhaustive()
    }
}

impl EventSubscription {
    /// Remove the associated subscriber. Calling this more than once is harmless.
    pub fn unsubscribe(&self) {
        if let Some(channel) = self.channel.upgrade() {
            channel.unsubscribe(self.id);
        }
    }
}

impl EventBus {
    /// Creates an empty root bus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a bus whose events also propagate to `parent`.
    #[must_use]
    pub fn with_parent(parent: EventBus) -> Self {
        let bus = Self::new();
        bus.inner
            .parent
            .set(parent)
            .unwrap_or_else(|_| unreachable!("new bus has no parent"));
        bus
    }

    /// Attaches a parent bus once, for buses created before their parent exists.
    ///
    /// # Errors
    /// if this bus already has a parent.
    pub(crate) fn set_parent(&self, parent: EventBus) -> std::io::Result<()> {
        self.inner
            .parent
            .set(parent)
            .map_err(|_| Error::other("event bus already has a parent"))
    }

    /// Subscribes to events of type `E`.
    ///
    /// # Errors
    /// if the stored channel type does not match `E`.
    pub fn subscribe<E: Event>(
        &self,
        subscriber: impl EventSubscriber<E>,
    ) -> std::io::Result<EventSubscription> {
        self.subscribe_entry::<E>(None, Arc::new(subscriber))
    }

    /// Subscribes to events of type `E` that satisfy `filter`.
    ///
    /// `filter` is checked before invoking the subscriber, so filtered-out
    /// events avoid both callback dispatch and panic-guard setup.
    ///
    /// # Errors
    /// if the stored channel type does not match `E`.
    pub fn subscribe_filtered<E: Event>(
        &self,
        filter: impl EventFilter<E>,
        subscriber: impl EventSubscriber<E>,
    ) -> std::io::Result<EventSubscription> {
        self.subscribe_entry::<E>(Some(Arc::new(filter)), Arc::new(subscriber))
    }

    fn subscribe_entry<E: Event>(
        &self,
        filter: Option<Arc<dyn EventFilter<E>>>,
        subscriber: Arc<dyn EventSubscriber<E>>,
    ) -> std::io::Result<EventSubscription> {
        let channel = Arc::clone(
            self.inner
                .channels
                .entry(TypeId::of::<E>())
                .or_insert_with(|| {
                    _ = self.inner.channel_count.fetch_add(1, Ordering::Relaxed);
                    Arc::new(TypedChannel::<E>::default())
                })
                .value(),
        );
        let typed_channel = channel
            .clone()
            .as_any_arc()
            .downcast::<TypedChannel<E>>()
            .map_err(|_| {
                Error::other(format!(
                    "event bus channel TypeId mismatch for {}",
                    std::any::type_name::<E>()
                ))
            })?;
        let id = typed_channel.subscribe(filter, subscriber)?;
        Ok(EventSubscription {
            channel: Arc::downgrade(&channel),
            id,
        })
    }

    /// Publishes `event` to subscribers of type `E` on this bus and its ancestors.
    ///
    /// Reentrant publication of the same event type on the same bus is rejected
    /// to prevent subscriber cycles from recursing indefinitely.
    ///
    /// # Errors
    /// if this event type is already being published on this bus in the current thread.
    pub fn publish<E: Event>(&self, event: &E) -> std::io::Result<()> {
        let Some(_guard) = PublishGuard::try_new((Arc::as_ptr(&self.inner), TypeId::of::<E>()))
        else {
            return Err(Error::other(format!(
                "reentrant EventBus publish of {}",
                std::any::type_name::<E>()
            )));
        };
        let mut current: &EventBus = self;
        loop {
            if 0 < current.inner.channel_count.load(Ordering::Relaxed) {
                // Clone the channel handle and drop the DashMap guard before callbacks.
                let channel = current
                    .inner
                    .channels
                    .get(&TypeId::of::<E>())
                    .map(|entry| Arc::clone(entry.value()));
                if let Some(channel) = channel {
                    channel.publish(event);
                }
            }
            let Some(parent) = current.inner.parent.get() else {
                break;
            };
            current = parent;
        }
        Ok(())
    }
}

thread_local! {
    static PUBLISH_STACK: RefCell<Vec<(*const EventBusInner, TypeId)>> = const { RefCell::new(Vec::new()) };
}

struct PublishGuard {
    key: (*const EventBusInner, TypeId),
}

impl PublishGuard {
    fn try_new(key: (*const EventBusInner, TypeId)) -> Option<Self> {
        PUBLISH_STACK.with(|stack| {
            let mut stack = stack.borrow_mut();
            if stack.contains(&key) {
                return None;
            }
            stack.push(key);
            Some(Self { key })
        })
    }
}

impl Drop for PublishGuard {
    fn drop(&mut self) {
        PUBLISH_STACK.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(index) = stack.iter().rposition(|&entry| entry == self.key) {
                _ = stack.swap_remove(index);
            }
        });
    }
}

/// Generates inherent subscription methods forwarding to an `EventBus` field.
///
/// Unlike `Deref`, this keeps the rest of the bus API private to the owning type.
macro_rules! impl_event_bus_methods {
    (<$($generic:tt),+> => $ty:ty, $field:ident) => {
        impl<$($generic),+> $ty {
            /// Subscribe to events published on this bus.
            ///
            /// # Errors
            /// if the stored channel type does not match `E`.
            pub fn subscribe<E: $crate::common::event_bus::Event>(
                &self,
                subscriber: impl $crate::common::event_bus::EventSubscriber<E>,
            ) -> std::io::Result<$crate::common::event_bus::EventSubscription> {
                self.$field.subscribe(subscriber)
            }

            /// Subscribe to events published on this bus that satisfy `filter`.
            ///
            /// # Errors
            /// if the stored channel type does not match `E`.
            pub fn subscribe_filtered<E: $crate::common::event_bus::Event>(
                &self,
                filter: impl $crate::common::event_bus::EventFilter<E>,
                subscriber: impl $crate::common::event_bus::EventSubscriber<E>,
            ) -> std::io::Result<$crate::common::event_bus::EventSubscription> {
                self.$field.subscribe_filtered(filter, subscriber)
            }
        }
    };
}

pub(crate) use impl_event_bus_methods;

trait AsAnyArc: Any {
    fn as_any_arc(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;
}

impl AsAnyArc for dyn ErasedChannel {
    fn as_any_arc(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    #[derive(Debug, PartialEq, Eq)]
    struct Alpha(u32);

    #[derive(Debug, PartialEq, Eq)]
    struct Beta(&'static str);

    struct Collector {
        seen: Arc<MutexVec<u32>>,
    }

    struct MutexVec<T>(RwLock<Vec<T>>);

    impl<T> MutexVec<T> {
        fn new() -> Self {
            Self(RwLock::new(Vec::new()))
        }

        fn push(&self, value: T) {
            self.0
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .push(value);
        }

        fn take(&self) -> Vec<T> {
            std::mem::take(&mut *self.0.write().unwrap_or_else(PoisonError::into_inner))
        }
    }

    impl EventSubscriber<Alpha> for Collector {
        fn on_event(&self, event: &Alpha) {
            self.seen.push(event.0);
        }
    }

    struct BetaCounter(Arc<AtomicUsize>);

    impl EventSubscriber<Beta> for BetaCounter {
        fn on_event(&self, _: &Beta) {
            _ = self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    struct PanickingSubscriber;

    impl EventSubscriber<Alpha> for PanickingSubscriber {
        fn on_event(&self, _: &Alpha) {
            panic!("subscriber panic");
        }
    }

    struct DynamicSubscriber {
        bus: EventBus,
        seen: Arc<MutexVec<u32>>,
        first: AtomicBool,
    }

    impl EventSubscriber<Alpha> for DynamicSubscriber {
        fn on_event(&self, event: &Alpha) {
            self.seen.push(event.0);
            if self.first.swap(false, Ordering::Relaxed) {
                _ = self
                    .bus
                    .subscribe(SecondSubscriber(Arc::clone(&self.seen)))
                    .expect("subscribe");
            }
        }
    }

    struct SecondSubscriber(Arc<MutexVec<u32>>);

    impl EventSubscriber<Alpha> for SecondSubscriber {
        fn on_event(&self, event: &Alpha) {
            self.0.push(event.0 + 1);
        }
    }

    struct UnsubscribeOnEvent {
        seen: Arc<MutexVec<u32>>,
        handle: Arc<RwLock<Option<EventSubscription>>>,
    }

    impl EventSubscriber<Alpha> for UnsubscribeOnEvent {
        fn on_event(&self, event: &Alpha) {
            self.seen.push(event.0);
            if let Some(handle) = self
                .handle
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                handle.unsubscribe();
            }
        }
    }

    #[test]
    fn publish_without_subscribers() {
        let bus = EventBus::new();
        _ = bus.publish(&Alpha(1));
        _ = bus.publish(&Beta("ignored"));
    }

    #[test]
    fn routes_multiple_event_types() {
        let bus = EventBus::new();
        let seen = Arc::new(MutexVec::new());
        let betas = Arc::new(AtomicUsize::new(0));
        let _alpha = bus
            .subscribe(Collector {
                seen: Arc::clone(&seen),
            })
            .expect("subscribe");
        let _beta = bus
            .subscribe(BetaCounter(Arc::clone(&betas)))
            .expect("subscribe");

        _ = bus.publish(&Alpha(7));
        _ = bus.publish(&Beta("hello"));
        assert_eq!(vec![7], seen.take());
        assert_eq!(1, betas.load(Ordering::Relaxed));
    }

    #[test]
    fn unsubscribe_stops_future_events() {
        let bus = EventBus::new();
        let a = Arc::new(MutexVec::new());
        let b = Arc::new(MutexVec::new());
        let handle = bus
            .subscribe(Collector {
                seen: Arc::clone(&a),
            })
            .expect("subscribe");
        let _other = bus
            .subscribe(Collector {
                seen: Arc::clone(&b),
            })
            .expect("subscribe");

        _ = bus.publish(&Alpha(1));
        handle.unsubscribe();
        handle.unsubscribe();
        _ = bus.publish(&Alpha(2));
        assert_eq!(vec![1], a.take());
        assert_eq!(vec![1, 2], b.take());
    }

    #[test]
    fn panic_is_isolated() {
        let bus = EventBus::new();
        let seen = Arc::new(MutexVec::new());
        let _panic = bus.subscribe(PanickingSubscriber).expect("subscribe");
        let _ok = bus
            .subscribe(Collector {
                seen: Arc::clone(&seen),
            })
            .expect("subscribe");
        _ = bus.publish(&Alpha(3));
        assert_eq!(vec![3], seen.take());
    }

    #[test]
    fn subscribe_during_dispatch() {
        let bus = EventBus::new();
        let seen = Arc::new(MutexVec::new());
        let _first = bus
            .subscribe(DynamicSubscriber {
                bus: bus.clone(),
                seen: Arc::clone(&seen),
                first: AtomicBool::new(true),
            })
            .expect("subscribe");
        _ = bus.publish(&Alpha(10));
        assert_eq!(vec![10], seen.take());
        _ = bus.publish(&Alpha(20));
        assert_eq!(vec![20, 21], seen.take());
    }

    #[test]
    fn unsubscribe_during_dispatch() {
        let bus = EventBus::new();
        let seen = Arc::new(MutexVec::new());
        let slot = Arc::new(RwLock::new(None));
        let handle = bus
            .subscribe(UnsubscribeOnEvent {
                seen: Arc::clone(&seen),
                handle: Arc::clone(&slot),
            })
            .expect("subscribe");
        *slot.write().unwrap_or_else(PoisonError::into_inner) = Some(handle);
        _ = bus.publish(&Alpha(1));
        _ = bus.publish(&Alpha(2));
        assert_eq!(vec![1], seen.take());
    }

    #[test]
    fn propagates_to_parent_bus() {
        let parent = EventBus::new();
        let child = EventBus::with_parent(parent.clone());
        let parent_seen = Arc::new(MutexVec::new());
        let child_seen = Arc::new(MutexVec::new());
        let parent_handle = parent
            .subscribe(Collector {
                seen: Arc::clone(&parent_seen),
            })
            .expect("subscribe");
        let _child = child
            .subscribe(Collector {
                seen: Arc::clone(&child_seen),
            })
            .expect("subscribe");

        _ = child.publish(&Alpha(1));
        assert_eq!(vec![1], child_seen.take());
        assert_eq!(vec![1], parent_seen.take());

        _ = parent.publish(&Alpha(2));
        assert_eq!(Vec::<u32>::new(), child_seen.take());
        assert_eq!(vec![2], parent_seen.take());

        parent_handle.unsubscribe();
        _ = child.publish(&Alpha(3));
        assert_eq!(vec![3], child_seen.take());
        assert_eq!(Vec::<u32>::new(), parent_seen.take());
    }

    struct EvenFilter;

    impl EventFilter<Alpha> for EvenFilter {
        fn matches(&self, event: &Alpha) -> bool {
            event.0 % 2 == 0
        }
    }

    #[test]
    fn subscribe_filtered_trait_and_closure() {
        let bus = EventBus::new();
        let even = Arc::new(MutexVec::new());
        let greater_than_two = Arc::new(MutexVec::new());
        let all = Arc::new(MutexVec::new());
        let handle = bus
            .subscribe_filtered(
                EvenFilter,
                Collector {
                    seen: Arc::clone(&even),
                },
            )
            .expect("subscribe");
        let _closure = bus
            .subscribe_filtered(
                |event: &Alpha| event.0 > 2,
                Collector {
                    seen: Arc::clone(&greater_than_two),
                },
            )
            .expect("subscribe");
        let _unfiltered = bus
            .subscribe(Collector {
                seen: Arc::clone(&all),
            })
            .expect("subscribe");

        for value in 1..=4 {
            _ = bus.publish(&Alpha(value));
        }
        assert_eq!(vec![2, 4], even.take());
        assert_eq!(vec![3, 4], greater_than_two.take());
        assert_eq!(vec![1, 2, 3, 4], all.take());

        handle.unsubscribe();
        _ = bus.publish(&Alpha(6));
        assert_eq!(Vec::<u32>::new(), even.take());
        assert_eq!(vec![6], greater_than_two.take());
        assert_eq!(vec![6], all.take());
    }

    struct ReentrantPublisher {
        bus: EventBus,
        calls: Arc<AtomicUsize>,
        rejected: Arc<AtomicUsize>,
    }

    impl EventSubscriber<Alpha> for ReentrantPublisher {
        fn on_event(&self, _: &Alpha) {
            _ = self.calls.fetch_add(1, Ordering::Relaxed);
            if self.calls.load(Ordering::Relaxed) < 10 && self.bus.publish(&Alpha(99)).is_err() {
                _ = self.rejected.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    #[test]
    fn reentrant_publish_is_blocked() {
        let bus = EventBus::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let rejected = Arc::new(AtomicUsize::new(0));
        let _subscription = bus
            .subscribe(ReentrantPublisher {
                bus: bus.clone(),
                calls: Arc::clone(&calls),
                rejected: Arc::clone(&rejected),
            })
            .expect("subscribe");
        assert!(bus.publish(&Alpha(1)).is_ok());
        assert_eq!(1, calls.load(Ordering::Relaxed));
        assert_eq!(1, rejected.load(Ordering::Relaxed));
    }
}
