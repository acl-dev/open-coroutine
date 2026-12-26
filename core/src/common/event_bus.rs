//! A generic, synchronous publish/subscribe bus keyed by event type.

use dashmap::DashMap;
use std::any::{Any, TypeId};
use std::fmt::{Debug, Formatter};
use std::io::Error;
use std::sync::atomic::{AtomicU64, Ordering};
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

trait ErasedChannel: Any + Debug + Send + Sync {
    fn publish(&self, event: &dyn Any);
    fn unsubscribe(&self, id: u64);
}

struct SubscriptionEntry<E> {
    id: u64,
    subscriber: Arc<dyn EventSubscriber<E>>,
}

impl<E> Clone for SubscriptionEntry<E> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            subscriber: Arc::clone(&self.subscriber),
        }
    }
}

struct TypedChannel<E: Event> {
    next_id: AtomicU64,
    subscribers: RwLock<Arc<Vec<SubscriptionEntry<E>>>>,
}

impl<E: Event> Default for TypedChannel<E> {
    fn default() -> Self {
        Self {
            next_id: AtomicU64::new(0),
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
    fn subscribe(&self, subscriber: impl EventSubscriber<E>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut guard = self
            .subscribers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::make_mut(&mut guard).push(SubscriptionEntry {
            id,
            subscriber: Arc::new(subscriber),
        });
        id
    }

    fn subscriber_count(&self) -> usize {
        self.subscribers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn publish(&self, event: &E) {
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
        Arc::make_mut(&mut guard).retain(|entry| entry.id != id);
    }
}

#[derive(Default)]
struct EventBusInner {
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
    pub fn subscribe<E: Event>(&self, subscriber: impl EventSubscriber<E>) -> EventSubscription {
        let channel = Arc::clone(
            self.inner
                .channels
                .entry(TypeId::of::<E>())
                .or_insert_with(|| Arc::new(TypedChannel::<E>::default()))
                .value(),
        );
        let id = channel
            .clone()
            .as_any_arc()
            .downcast::<TypedChannel<E>>()
            .unwrap_or_else(|_| unreachable!("channel TypeId must match E"))
            .subscribe(subscriber);
        EventSubscription {
            channel: Arc::downgrade(&channel),
            id,
        }
    }

    /// Publishes `event` to subscribers of type `E` on this bus and its ancestors.
    pub fn publish<E: Event>(&self, event: &E) {
        let mut bus = self.clone();
        loop {
            // Clone the channel handle and drop the DashMap guard before callbacks.
            let channel = bus
                .inner
                .channels
                .get(&TypeId::of::<E>())
                .map(|entry| Arc::clone(entry.value()));
            if let Some(channel) = channel {
                channel.publish(event);
            }
            let Some(parent) = bus.inner.parent.get().cloned() else {
                break;
            };
            bus = parent;
        }
    }
}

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
                _ = self.bus.subscribe(SecondSubscriber(Arc::clone(&self.seen)));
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
        bus.publish(&Alpha(1));
        bus.publish(&Beta("ignored"));
    }

    #[test]
    fn routes_multiple_event_types() {
        let bus = EventBus::new();
        let seen = Arc::new(MutexVec::new());
        let betas = Arc::new(AtomicUsize::new(0));
        let _alpha = bus.subscribe(Collector {
            seen: Arc::clone(&seen),
        });
        let _beta = bus.subscribe(BetaCounter(Arc::clone(&betas)));

        bus.publish(&Alpha(7));
        bus.publish(&Beta("hello"));
        assert_eq!(vec![7], seen.take());
        assert_eq!(1, betas.load(Ordering::Relaxed));
    }

    #[test]
    fn unsubscribe_stops_future_events() {
        let bus = EventBus::new();
        let a = Arc::new(MutexVec::new());
        let b = Arc::new(MutexVec::new());
        let handle = bus.subscribe(Collector {
            seen: Arc::clone(&a),
        });
        let _other = bus.subscribe(Collector {
            seen: Arc::clone(&b),
        });

        bus.publish(&Alpha(1));
        handle.unsubscribe();
        handle.unsubscribe();
        bus.publish(&Alpha(2));
        assert_eq!(vec![1], a.take());
        assert_eq!(vec![1, 2], b.take());
    }

    #[test]
    fn panic_is_isolated() {
        let bus = EventBus::new();
        let seen = Arc::new(MutexVec::new());
        let _panic = bus.subscribe(PanickingSubscriber);
        let _ok = bus.subscribe(Collector {
            seen: Arc::clone(&seen),
        });
        bus.publish(&Alpha(3));
        assert_eq!(vec![3], seen.take());
    }

    #[test]
    fn subscribe_during_dispatch() {
        let bus = EventBus::new();
        let seen = Arc::new(MutexVec::new());
        let _first = bus.subscribe(DynamicSubscriber {
            bus: bus.clone(),
            seen: Arc::clone(&seen),
            first: AtomicBool::new(true),
        });
        bus.publish(&Alpha(10));
        assert_eq!(vec![10], seen.take());
        bus.publish(&Alpha(20));
        assert_eq!(vec![20, 21], seen.take());
    }

    #[test]
    fn unsubscribe_during_dispatch() {
        let bus = EventBus::new();
        let seen = Arc::new(MutexVec::new());
        let slot = Arc::new(RwLock::new(None));
        let handle = bus.subscribe(UnsubscribeOnEvent {
            seen: Arc::clone(&seen),
            handle: Arc::clone(&slot),
        });
        *slot.write().unwrap_or_else(PoisonError::into_inner) = Some(handle);
        bus.publish(&Alpha(1));
        bus.publish(&Alpha(2));
        assert_eq!(vec![1], seen.take());
    }

    #[test]
    fn propagates_to_parent_bus() {
        let parent = EventBus::new();
        let child = EventBus::with_parent(parent.clone());
        let parent_seen = Arc::new(MutexVec::new());
        let child_seen = Arc::new(MutexVec::new());
        let parent_handle = parent.subscribe(Collector {
            seen: Arc::clone(&parent_seen),
        });
        let _child = child.subscribe(Collector {
            seen: Arc::clone(&child_seen),
        });

        child.publish(&Alpha(1));
        assert_eq!(vec![1], child_seen.take());
        assert_eq!(vec![1], parent_seen.take());

        parent.publish(&Alpha(2));
        assert_eq!(Vec::<u32>::new(), child_seen.take());
        assert_eq!(vec![2], parent_seen.take());

        parent_handle.unsubscribe();
        child.publish(&Alpha(3));
        assert_eq!(vec![3], child_seen.take());
        assert_eq!(Vec::<u32>::new(), parent_seen.take());
    }
}
