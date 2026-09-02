//! A `Source` abstraction over beachcomber (`comb`), plus a map-backed
//! stand-in for tests and for plugin widgets that carry their own inline
//! data instead of a comb round-trip.
//!
//! # Timing
//!
//! `ClientConfig.timeout` (50ms here, the same value `git::try_comb` uses)
//! bounds each read and write *on an already-open socket*. It does **not**
//! bound connecting: `libbeachcomber::connect_with_retry` retries
//! `NotFound`/`ConnectionRefused` with 250ms, 500ms and 1s sleeps — up to
//! 1.75s — and `auto_start: true` may additionally spawn `comb daemon` and
//! wait up to roughly 1.63s for it. Those costs are paid only when no daemon is
//! listening or one is restarting (which happens once after a materialisation
//! write, plan Task 9), and `auto_start: true` is kept so that scanline —
//! often the first comb client on a machine — starts the daemon the way
//! `git::try_comb` does today; every steady-state render pays the fast path.
//! A daemon that is absent and cannot be started fails once per render at
//! the `find_or_start_socket` probe, before any retry sleep. The crate-level
//! "never block on network I/O" constraint is about HTTP; this is a local
//! socket with bounded worst cases, accepted deliberately.

use crate::debug_log;
use libbeachcomber::{Client, ClientConfig, CombError, CombResult, Session};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

// ─── Fetch / Source ─────────────────────────────────────────────────────────

/// Outcome of a `Source::get`, distinguishing a semantic miss (the provider
/// exists but hasn't computed this key, or the key genuinely doesn't exist)
/// from an outage (no daemon, transport error).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetch {
    Hit {
        stale: bool,
        age_ms: u64,
    },
    Miss,
    /// No daemon, or a transport-level error — not a semantic miss.
    Unavailable,
}

/// A source of widget data, keyed by dotted path (`"provider.field.sub"`).
pub trait Source {
    /// Store `data` under `key`, at cache coordinate `path` (`None` for the
    /// pathless global slot; `Some(coordinate)` for a path-scoped slot, such
    /// as the session-keyed slot `collect::publish_scanline` writes — spec
    /// §3.4: beachcomber treats `put --path` as a verbatim cache coordinate,
    /// not a filesystem lookup). `data` must be a JSON object; its top-level
    /// keys become the provider's fields. Returns whether the write
    /// succeeded.
    fn put(
        &mut self,
        key: &str,
        data: serde_json::Value,
        ttl: Option<&str>,
        path: Option<&str>,
    ) -> bool;
    /// Look up `key`, returning the value (if any) and how the lookup went.
    fn get(&mut self, key: &str) -> (Option<serde_json::Value>, Fetch);
    /// Whether this source can currently serve requests at all.
    fn available(&self) -> bool;
    /// Pre-populate this render's answer for `key` without a round trip —
    /// used by `materialise::build_auto_sources` to seed each
    /// `<name>.widgets.<key>` entry from the `<name>.widgets` object it
    /// already holds, so the binder's later per-key `get` for the exact same
    /// key is a map lookup instead of a second socket round trip (and avoids
    /// a torn-read window where the object could change between the two
    /// fetches). A no-op default for a source with nothing to seed
    /// (`CombSource`, `MapSource`); [`CachedSource`] is the one that matters.
    fn seed(&mut self, _key: &str, _value: Option<serde_json::Value>, _fetch: Fetch) {}
}

/// Maps a `CombError` from a `get` to a [`Fetch`] outcome.
///
/// `ServerError` messages starting with `"unknown field: "` or
/// `"unknown provider: "` are the daemon reporting a failed nested sub-path
/// whose head exists (e.g. `clockplug.widgets.nonesuch`) or a provider no
/// config defines — both are semantic misses of the requested widget, not
/// outages, so they map to `Miss`. Every other error is an outage:
/// `Unavailable`. String-prefix matching is the only signal the wire gives;
/// the prefix is pinned by beachcomber's own tests.
pub fn fetch_of_error(e: &CombError) -> Fetch {
    if let CombError::ServerError(msg) = e
        && (msg.starts_with("unknown field: ") || msg.starts_with("unknown provider: "))
    {
        return Fetch::Miss;
    }
    Fetch::Unavailable
}

// ─── CombSource ──────────────────────────────────────────────────────────────

/// A `Source` backed by a beachcomber session. `path` is the activity-locus
/// root (the same root `git.rs` resolves; `None` when there is none) and is
/// passed as the `path` argument of every `get` — a path-scoped provider
/// (`git.*`, a user provider with `scope = "path"`) resolves against
/// scanline's workspace, not the daemon's cwd or the global slot. `put`'s
/// path is unrelated to `self.path`: it is supplied explicitly per call by
/// the caller (`Source::put`'s `path` argument), so `collect::publish_scanline`
/// can put the session payload under a session-keyed coordinate and the
/// (distinct) global payload pathless (comb-model-correction plan Task 1).
pub struct CombSource {
    session: Option<Session>,
    path: Option<String>,
    logged: HashSet<String>,
    connect_error: Option<CombError>,
}

impl CombSource {
    /// Opens a beachcomber session, or leaves this source unavailable if
    /// one can't be opened (no daemon, and none could be started).
    pub fn connect(path: Option<&Path>) -> Self {
        let client = Client::with_config(ClientConfig {
            timeout: Duration::from_millis(50),
            auto_start: true,
        });
        let (session, connect_error) = match client.session() {
            Ok(session) => (Some(session), None),
            Err(e) => (None, Some(e)),
        };
        Self {
            session,
            path: path.map(|p| p.to_string_lossy().into_owned()),
            logged: HashSet::new(),
            connect_error,
        }
    }

    /// The error from a failed connect attempt — `None` when connected. Used
    /// for the `comb: connect ok|unavailable (<cause>)` debug line (Task 9);
    /// there is only one constructor, so this is `None` iff [`Self::available`]
    /// is `true`.
    pub fn connect_error(&self) -> Option<&CombError> {
        self.connect_error.as_ref()
    }
}

impl Source for CombSource {
    fn put(
        &mut self,
        key: &str,
        data: serde_json::Value,
        ttl: Option<&str>,
        path: Option<&str>,
    ) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        match session.put(key, data, ttl, path) {
            Ok(()) => true,
            Err(e) => {
                debug_log!("comb: put {key}: {e}");
                false
            }
        }
    }

    fn get(&mut self, key: &str) -> (Option<serde_json::Value>, Fetch) {
        let Some(session) = self.session.as_mut() else {
            return (None, Fetch::Unavailable);
        };
        match session.get(key, self.path.as_deref()) {
            Ok(CombResult::Hit {
                data,
                age_ms,
                stale,
            }) => (
                Some(data.as_value().clone()),
                Fetch::Hit {
                    stale,
                    age_ms: age_ms as u64,
                },
            ),
            Ok(CombResult::Miss) => (None, Fetch::Miss),
            Err(e) => {
                if self.logged.insert(key.to_string()) {
                    debug_log!("comb: get {key}: {e}");
                }
                (None, fetch_of_error(&e))
            }
        }
    }

    fn available(&self) -> bool {
        self.session.is_some()
    }
}

// ─── MapSource ───────────────────────────────────────────────────────────────

/// A `Source` backed by an in-memory map (`provider` → its JSON object).
/// Used by tests and by plugin widgets that carry inline data rather than a
/// comb round-trip. Always available.
#[derive(Default)]
pub struct MapSource {
    pub data: serde_json::Map<String, serde_json::Value>,
    /// Every `put` this source has received, in call order, as
    /// `(key, data, path)` — lets a test assert both of
    /// `collect::publish_scanline`'s puts happened, each with its own
    /// payload (session-filtered at the session-keyed path, global-filtered
    /// pathless — comb-model-correction plan Task 1).
    pub puts: Vec<(String, serde_json::Value, Option<String>)>,
}

impl MapSource {
    /// A `MapSource` with a single provider's value pre-populated.
    pub fn with(provider: &str, value: serde_json::Value) -> Self {
        let mut data = serde_json::Map::new();
        data.insert(provider.to_string(), value);
        Self {
            data,
            puts: Vec::new(),
        }
    }

    /// Replaces `provider`'s stored object.
    pub fn insert(&mut self, provider: &str, value: serde_json::Value) {
        self.data.insert(provider.to_string(), value);
    }
}

impl Source for MapSource {
    fn put(
        &mut self,
        key: &str,
        data: serde_json::Value,
        _ttl: Option<&str>,
        path: Option<&str>,
    ) -> bool {
        self.puts
            .push((key.to_string(), data.clone(), path.map(str::to_string)));
        self.insert(key, data);
        true
    }

    /// Walks `key` as a dotted path into the stored provider object: the
    /// first segment selects the provider, remaining segments walk nested
    /// object fields. A provider-only key (no dot) returns the provider's
    /// whole value as a hit — the same shape `CombSource` returns for a
    /// providers-only comb query.
    fn get(&mut self, key: &str) -> (Option<serde_json::Value>, Fetch) {
        let mut segments = key.split('.');
        let Some(provider) = segments.next() else {
            return (None, Fetch::Miss);
        };
        let Some(mut value) = self.data.get(provider) else {
            return (None, Fetch::Miss);
        };
        for segment in segments {
            let Some(next) = value.as_object().and_then(|o| o.get(segment)) else {
                return (None, Fetch::Miss);
            };
            value = next;
        }
        (
            Some(value.clone()),
            Fetch::Hit {
                stale: false,
                age_ms: 0,
            },
        )
    }

    fn available(&self) -> bool {
        true
    }
}

// ─── CachedSource ────────────────────────────────────────────────────────────

/// A `Source` that memoises each distinct key's `get` result — hit, miss, or
/// unavailable alike — for as long as this wrapper lives. A single render
/// pass may ask for the same key more than once (a virtual field's own
/// expression re-deriving a ref another `<text>` node already fetched, or
/// two nodes referencing the same provider field); this turns every repeat
/// into a map lookup instead of a second round trip to `inner`.
///
/// `put` passes straight through and does not invalidate the cache: a
/// `put`/`render` pass never interleaves — every `put` for a render happens
/// before that render's `get`s start — so there is nothing to invalidate.
/// Task 9's `main.rs` wraps the render's `CombSource` in one of these
/// (`CombBinder.source` is `&mut dyn Source` — the wrapping is the caller's
/// job, not `bind.rs`'s). `Source::seed` pre-populates a cache entry
/// directly, without an `inner` round trip — `materialise::build_auto_sources`
/// uses it so a `<name>.widgets.<key>` value it already has in hand (from
/// the `<name>.widgets` fetch) doesn't cost the binder a second socket trip.
pub struct CachedSource<'a> {
    inner: &'a mut dyn Source,
    cache: HashMap<String, (Option<serde_json::Value>, Fetch)>,
}

impl<'a> CachedSource<'a> {
    pub fn new(inner: &'a mut dyn Source) -> Self {
        Self {
            inner,
            cache: HashMap::new(),
        }
    }
}

impl Source for CachedSource<'_> {
    fn put(
        &mut self,
        key: &str,
        data: serde_json::Value,
        ttl: Option<&str>,
        path: Option<&str>,
    ) -> bool {
        self.inner.put(key, data, ttl, path)
    }

    fn get(&mut self, key: &str) -> (Option<serde_json::Value>, Fetch) {
        if let Some(cached) = self.cache.get(key) {
            return cached.clone();
        }
        let result = self.inner.get(key);
        self.cache.insert(key.to_string(), result.clone());
        result
    }

    fn available(&self) -> bool {
        self.inner.available()
    }

    fn seed(&mut self, key: &str, value: Option<serde_json::Value>, fetch: Fetch) {
        self.cache.insert(key.to_string(), (value, fetch));
    }
}
