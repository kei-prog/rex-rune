//! AT-SPI for a surface: AccessKit's Unix adapter registers the app on the accessibility bus
//! once the desktop turns it on, with each surface as one of its windows. It needs no window
//! handle, so layer-shell overlays have a tree too.

use accesskit::Rect;

use super::{Actions, Activation, Deactivation};

pub(super) struct Adapter(accesskit_unix::Adapter);

impl Adapter {
    pub(super) fn new(activation: Activation, actions: Actions, deactivation: Deactivation) -> Self {
        #[cfg(feature = "dbus")]
        status::watch(&activation.0);
        Adapter(accesskit_unix::Adapter::new(activation, actions, deactivation))
    }

    pub(super) fn update(&mut self, update: accesskit::TreeUpdate) {
        self.0.update_if_active(|| update);
    }

    pub(super) fn focus(&mut self, focused: bool) {
        self.0.update_window_focus_state(focused);
    }

    pub(super) fn bounds(&mut self, outer: [f64; 4], inner: [f64; 4]) {
        let rect = |r: [f64; 4]| Rect { x0: r[0], y0: r[1], x1: r[0] + r[2], y1: r[1] + r[3] };
        self.0.set_root_window_bounds(rect(outer), rect(inner));
    }
}

/// Whether AT-SPI currently reports `org.a11y.Status.ScreenReaderEnabled == true` on the Linux
/// session bus. Returns `false` when `dbus` is disabled or `org.a11y.Bus` is unavailable.
pub(super) fn screen_reader_active() -> bool {
    #[cfg(feature = "dbus")]
    {
        status::screen_reader_active()
    }
    #[cfg(not(feature = "dbus"))]
    {
        false
    }
}

#[cfg(feature = "dbus")]
pub(super) mod status {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, Weak};
    use std::time::Duration;

    use futures_lite::{FutureExt, StreamExt};
    use zbus::connection::Builder;
    use zbus::zvariant::{OwnedValue, Value};
    use zbus::{Connection, Executor, Proxy};

    use super::super::Shared;
    use crate::platform::portal;

    const A11Y_BUS_DEST: &str = "org.a11y.Bus";
    const A11Y_BUS_PATH: &str = "/org/a11y/bus";
    const DBUS_PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
    const A11Y_STATUS_IFACE: &str = "org.a11y.Status";
    const SCREEN_READER_PROP: &str = "ScreenReaderEnabled";
    const RPC_TIMEOUT: Duration = Duration::from_secs(10);

    /// The errors an `org.a11y.Bus` without a `ScreenReaderEnabled` property answers `Get`
    /// with (KDE Plasma's says `InvalidArgs: No such property`). They mean "no screen reader",
    /// not a broken bus.
    const MISSING_PROPERTY_ERRORS: [&str; 2] =
        ["org.freedesktop.DBus.Error.InvalidArgs", "org.freedesktop.DBus.Error.UnknownProperty"];

    pub(in super::super) const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
    pub(in super::super) const MAX_BACKOFF: Duration = Duration::from_secs(30);

    static SCREEN_READER: AtomicBool = AtomicBool::new(false);
    static WATCH_STARTED: AtomicBool = AtomicBool::new(false);
    static UNRELEASED_REPORTED: AtomicBool = AtomicBool::new(false);
    static LINKS: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

    pub(super) fn screen_reader_active() -> bool {
        SCREEN_READER.load(Ordering::Acquire)
    }

    /// Registers `shared` for change wakes and lazily starts the off-UI-thread AT-SPI status
    /// watcher once per process. If thread spawn fails, resets `WATCH_STARTED` so a later
    /// adapter can retry.
    pub(super) fn watch(shared: &Arc<Shared>) {
        {
            let mut links = LINKS.lock().unwrap_or_else(|e| e.into_inner());
            links.retain(|w| w.strong_count() > 0);
            links.push(Arc::downgrade(shared));
        }
        if WATCH_STARTED.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
            && std::thread::Builder::new()
                .name("rune-a11y-status".into())
                .spawn(|| {
                    async_io::block_on(run_watch());
                })
                .is_err()
        {
            WATCH_STARTED.store(false, Ordering::Release);
        }
    }

    /// Extracts a `bool` from a D-Bus `Value`, unwrapping nested variant layers.
    pub(in super::super) fn decode_bool_value(value: &Value<'_>) -> Option<bool> {
        match value {
            Value::Bool(b) => Some(*b),
            Value::Value(inner) => decode_bool_value(inner),
            _ => None,
        }
    }

    /// Decodes a `Get("org.a11y.Status", "ScreenReaderEnabled")` reply, defaulting to `false`.
    pub(in super::super) fn decode_screen_reader_reply(value: &Value<'_>) -> bool {
        decode_bool_value(value).unwrap_or(false)
    }

    /// Decodes an `org.freedesktop.DBus.Properties.PropertiesChanged` map for `org.a11y.Status`.
    pub(in super::super) fn decode_properties_changed(
        iface: &str,
        changed: &HashMap<String, OwnedValue>,
    ) -> Option<bool> {
        if iface != A11Y_STATUS_IFACE {
            return None;
        }
        changed.get(SCREEN_READER_PROP).and_then(|v| decode_bool_value(v))
    }

    /// Bounded exponential backoff (`1 s, 2 s, 4 s, 8 s, 16 s, 30 s, ...`) between D-Bus
    /// reconnect attempts.
    pub(in super::super) fn reconnect_backoff(attempt: u32) -> Duration {
        let shift = attempt.min(5);
        let secs = INITIAL_BACKOFF.as_secs().saturating_mul(1u64 << shift);
        Duration::from_secs(secs).min(MAX_BACKOFF)
    }

    /// How a `Get("org.a11y.Status", "ScreenReaderEnabled")` failed.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in super::super) enum ReadError {
        /// The accessibility bus answered, without the property: no screen reader. The
        /// connection is fine and stays.
        MissingProperty,
        /// Any other answer, or none: the connection goes and is made again.
        Failed,
    }

    /// Sorts a failed `Get` into a missing property (`InvalidArgs`, `UnknownProperty`) or a
    /// failure of the bus, the connection or the service.
    pub(in super::super) fn classify_read_error(error: &zbus::Error) -> ReadError {
        let missing = match error {
            zbus::Error::MethodError(name, _, _) => MISSING_PROPERTY_ERRORS.contains(&name.as_str()),
            zbus::Error::FDO(error) => {
                matches!(**error, zbus::fdo::Error::InvalidArgs(_) | zbus::fdo::Error::UnknownProperty(_))
            }
            _ => false,
        };
        if missing { ReadError::MissingProperty } else { ReadError::Failed }
    }

    /// Resolves the first `Get` on a new connection: `Some(screen_reader_enabled)` keeps the
    /// connection and watches it, a missing property included (`false`); `None` gives it up.
    pub(in super::super) fn resolve_initial_read(reply: Result<&Value<'_>, ReadError>) -> Option<bool> {
        match reply {
            Ok(value) => Some(decode_screen_reader_reply(value)),
            Err(ReadError::MissingProperty) => Some(false),
            Err(ReadError::Failed) => None,
        }
    }

    /// Resolves a `Get("org.a11y.Status", "ScreenReaderEnabled")` refresh after an invalidation
    /// signal into `(screen_reader_enabled, should_reconnect)`. A missing property is `false` on
    /// the same connection. Failures and timeouts reset the cached state to `false` and request a
    /// reconnect so a dead bus never leaves `true` stale.
    pub(in super::super) fn resolve_invalidation_read(
        reply: Option<Result<&Value<'_>, ReadError>>,
    ) -> (bool, bool) {
        match reply {
            Some(Ok(value)) => (decode_screen_reader_reply(value), false),
            Some(Err(ReadError::MissingProperty)) => (false, false),
            Some(Err(ReadError::Failed)) | None => (false, true),
        }
    }

    /// Updates `flag` to `enabled` and returns `true` only when the value changed.
    pub(in super::super) fn update_cached_flag(flag: &AtomicBool, enabled: bool) -> bool {
        flag.swap(enabled, Ordering::AcqRel) != enabled
    }

    fn store_and_wake(enabled: bool) {
        if !update_cached_flag(&SCREEN_READER, enabled) {
            return;
        }
        let targets: Vec<Arc<Shared>> = {
            let mut links = LINKS.lock().unwrap_or_else(|e| e.into_inner());
            links.retain(|w| w.strong_count() > 0);
            links.iter().filter_map(Weak::upgrade).collect()
        };
        for shared in targets {
            shared.wake();
        }
    }

    async fn run_watch() {
        let mut attempt = 0u32;
        loop {
            let watched = match Builder::session() {
                Ok(builder) => watch_bus(builder, &store_and_wake).await,
                Err(_) => Watched { attached: false, released: true },
            };
            if !watched.released && !UNRELEASED_REPORTED.swap(true, Ordering::Relaxed) {
                eprintln!("rune: the screen reader watcher could not release its D-Bus connection");
            }
            // No connection, or it ended: clear any stale `true` and reconnect with bounded
            // exponential backoff.
            store_and_wake(false);
            if watched.attached {
                attempt = 0;
            }
            async_io::Timer::after(reconnect_backoff(attempt)).await;
            attempt = attempt.saturating_add(1);
        }
    }

    /// How one connection's watch ended.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in super::super) struct Watched {
        /// It subscribed and read the state, so the next attempt starts its backoff over.
        pub(in super::super) attached: bool,
        /// Nothing holds the connection any more and its executor ran dry, so its socket is
        /// closed: no clone, signal stream, proxy, match-removal task or socket reader is left.
        pub(in super::super) released: bool,
    }

    /// Connects with `builder`, subscribes to `PropertiesChanged` on `org.a11y.Bus`, reads
    /// `ScreenReaderEnabled` and reports every value to `store` until the connection fails, then
    /// releases it.
    ///
    /// The connection runs on an executor this function ticks (`internal_executor(false)`).
    /// zbus queues a `RemoveMatch` task holding a clone of the connection whenever a signal
    /// stream or proxy drops, and its own executor thread stops once it runs out of tasks: a
    /// task queued after that never ran, and its clone kept the socket open for the life of the
    /// process (#439, one socket per reconnect). Here the queued tasks run while `release` ticks.
    pub(in super::super) async fn watch_bus(builder: Builder<'static>, store: &impl Fn(bool)) -> Watched {
        let Some(Ok(conn)) = portal::timeout(RPC_TIMEOUT, builder.internal_executor(false).build()).await else {
            return Watched { attached: false, released: true };
        };
        let executor = conn.executor().clone();
        let attached = watch_connection(&conn, store).or(tick(&executor)).await;
        let released = release(conn, &executor).await;
        Watched { attached, released }
    }

    /// Runs the connection's tasks (its socket reader, queued match removals) for as long as
    /// it is polled.
    async fn tick(executor: &Executor<'static>) -> bool {
        loop {
            executor.tick().await;
        }
    }

    async fn read_screen_reader(proxy: &Proxy<'_>) -> Result<OwnedValue, ReadError> {
        proxy
            .call::<_, _, OwnedValue>("Get", &(A11Y_STATUS_IFACE, SCREEN_READER_PROP))
            .await
            .map_err(|error| classify_read_error(&error))
    }

    /// Watches one connection: true once it attached. The proxy and signal stream go before
    /// this returns, so `release` finds only the connection itself.
    async fn watch_connection(conn: &Connection, store: &impl Fn(bool)) -> bool {
        let setup = portal::timeout(RPC_TIMEOUT, async {
            let proxy = zbus::proxy::Builder::<Proxy<'static>>::new(conn)
                .destination(A11Y_BUS_DEST)
                .ok()?
                .path(A11Y_BUS_PATH)
                .ok()?
                .interface(DBUS_PROPS_IFACE)
                .ok()?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await
                .ok()?;
            // Subscribe before the initial read so a toggle in between is not lost.
            let changes = proxy.receive_signal("PropertiesChanged").await.ok()?;
            let initial = read_screen_reader(&proxy).await;
            Some((proxy, changes, initial))
        })
        .await
        .flatten();
        let Some((proxy, mut changes, initial)) = setup else { return false };
        let Some(enabled) = resolve_initial_read(initial.as_ref().map(|v| &**v).map_err(|e| *e)) else {
            drop(changes);
            drop(proxy);
            return false;
        };
        store(enabled);

        while let Some(message) = changes.next().await {
            let Ok((iface, changed, invalidated)) = message
                .body()
                .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
            else {
                continue;
            };
            if let Some(enabled) = decode_properties_changed(&iface, &changed) {
                store(enabled);
            } else if iface == A11Y_STATUS_IFACE
                && invalidated.iter().any(|prop| prop == SCREEN_READER_PROP)
            {
                let reply = portal::timeout(RPC_TIMEOUT, read_screen_reader(&proxy)).await;
                let (enabled, reconnect) =
                    resolve_invalidation_read(reply.as_ref().map(|r| r.as_ref().map(|v| &**v).map_err(|e| *e)));
                store(enabled);
                if reconnect {
                    break;
                }
            }
        }
        drop(changes);
        drop(proxy);
        true
    }

    /// Closes `conn` and runs its executor until every reference to the connection has gone
    /// and no task is left: true when that happened within `RPC_TIMEOUT`. Closing first makes
    /// the queued `RemoveMatch` calls and the socket reader end at once, whatever the bus does.
    async fn release(conn: Connection, executor: &Executor<'static>) -> bool {
        let drained = async {
            drop(conn.clone().close().await);
            conn.graceful_shutdown().or(async {
                tick(executor).await;
            })
            .await;
            while !executor.is_empty() {
                executor.tick().await;
            }
        };
        portal::timeout(RPC_TIMEOUT, drained).await.is_some()
    }
}
