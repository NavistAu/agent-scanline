//! scanline's side of beachcomber (`comb`): the one connection a render
//! opens, the memo every read of that render goes through, and a map-backed
//! stand-in for tests.
//!
//! Reads are `libbeachcomber::resolve::Fetch` requests, so the same objects
//! feed the natives' raw reads (`collect`) and the resolver (`template`).
//! [`Memo`] makes each distinct `(key, path)` one round trip for the whole
//! render: the resolver memoises within one resolution, and a render is
//! many resolutions (one per widget) plus the natives' reads.
//!
//! # Timing
//!
//! `ClientConfig.timeout` ([`TIMEOUT`]) bounds each read and write on the open
//! socket. Connecting retries for up to 1.5s (5ms doubling), and
//! `auto_start: true` may spawn `comb daemon` and wait for it: both are paid
//! only when no daemon is listening, and keep scanline — often the first
//! comb client on a machine — starting the daemon. A transport failure
//! mid-render closes the session for the rest of the render: after a timed
//! out read, the next line on the socket may be the late answer to the
//! previous request. The crate-level "never block on network I/O" rule is
//! about HTTP; this is a local socket with a bounded worst case, accepted
//! deliberately.

use crate::ansi;
use crate::debug_log;
use libbeachcomber::Wait;
use libbeachcomber::resolve::{Fetch, FetchError, Got, MemoWrite};
use libbeachcomber::{Client, ClientConfig, CombError, Session, key};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::time::Duration;

/// How long a read waits for a run. `Wait::Budget` would not do: it bounds a
/// read with a record, but a cold one waits for the run's end, and a long
/// branch's diff outlasts [`TIMEOUT`], losing the whole first render. The one
/// place this is decided: a read past it answers with what is stored.
pub const WAIT: Wait = Wait::For(Duration::from_millis(100));

/// The socket's bound: past [`WAIT`], so a read answers before it is given up on.
const TIMEOUT: Duration = Duration::from_millis(150);

/// Whether a widget template may call `exec()`: a widget template is the
/// user's own config (a drop-in like chronoclaude's runs a script), as
/// `comb get` treats it. A `<text>` template never may.
pub const EXEC: bool = true;

/// What a read found, for the debug line's `source=`/`comb_probe=` fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    Hit {
        stale: bool,
        age_ms: u64,
    },
    Miss,
    /// No daemon, or a transport failure: not a semantic miss.
    Unavailable,
}

impl Lookup {
    /// The lookup an answer is.
    pub fn of(answer: &Result<Option<Got>, FetchError>) -> Self {
        match answer {
            Ok(Some(got)) if got.data.is_some() => Lookup::Hit {
                stale: got.stale.unwrap_or(false),
                age_ms: got.age_ms.unwrap_or(0) as u64,
            },
            Ok(_) | Err(FetchError::Rejected(_)) => Lookup::Miss,
            Err(FetchError::Transport(_)) => Lookup::Unavailable,
        }
    }
}

/// Where a render's puts go.
pub trait Store {
    /// Store `data` under `key` at `path` (`None` is the global entry), for
    /// `ttl`. Whether the write succeeded.
    fn put(&mut self, key: &str, data: Value, ttl: Option<&str>, path: Option<&str>) -> bool;
}

/// One daemon answer, read raw: the data at `key` from `path`, `None` on a
/// miss or any failure. For the natives' reads, which need no template.
pub fn read(fetch: &mut dyn Fetch, key: &str, path: Option<&str>) -> Option<Value> {
    fetch.get(key, path, false, WAIT).ok()??.data
}

// ─── Daemon ─────────────────────────────────────────────────────────────────

/// The beachcomber daemon, over one session for the whole render.
pub struct Daemon {
    session: Option<Session>,
    /// Why there is no session, for the debug line.
    down: Option<String>,
}

impl Daemon {
    /// Opens the render's session, starting the daemon if none is running;
    /// unavailable when neither works.
    pub fn connect() -> Self {
        let client = Client::with_config(ClientConfig {
            timeout: TIMEOUT,
            auto_start: true,
            exec: EXEC,
        });
        match client.session() {
            Ok(session) => Self {
                session: Some(session),
                down: None,
            },
            Err(e) => Self {
                session: None,
                down: Some(e.to_string()),
            },
        }
    }

    /// Why the daemon is unavailable; `None` while the session is open.
    pub fn down(&self) -> Option<&str> {
        self.down.as_deref()
    }
}

impl Fetch for Daemon {
    fn get(
        &mut self,
        key: &str,
        path: Option<&str>,
        force: bool,
        wait: Wait,
    ) -> Result<Option<Got>, FetchError> {
        let Some(session) = self.session.as_mut() else {
            return Err(FetchError::Transport(CombError::DaemonNotRunning));
        };
        let answer = Fetch::get(session, key, path, force, wait);
        if let Err(FetchError::Transport(e)) = &answer {
            debug_log!("comb: get {key}: {e} — closing the session for this render");
            self.down = Some(e.to_string());
            self.session = None;
        }
        answer
    }

    fn memo(&mut self, write: &MemoWrite) -> Result<(), FetchError> {
        let Some(session) = self.session.as_mut() else {
            return Err(FetchError::Transport(CombError::DaemonNotRunning));
        };
        Fetch::memo(session, write)
    }
}

impl Store for Daemon {
    fn put(&mut self, key: &str, data: Value, ttl: Option<&str>, path: Option<&str>) -> bool {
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
}

// ─── Memo ───────────────────────────────────────────────────────────────────

/// The answer to one `(key, path)`, kept for the render: a node, or the
/// daemon's refusal of the key.
type Answer = Result<Option<Got>, String>;

/// Every daemon answer of one render, each asked for once. A transport
/// failure is not an answer and is not kept ([`Daemon`] closes its session
/// on one, so asking again costs nothing). A provider's data is sanitised on
/// the way in, as everything that enters a template is: a filter counts
/// visible characters, and no escape sequence reaches a widget from data. A
/// facet's (`p:template`, `p:macro`) is configuration, and kept as written.
///
/// `force` is never set by scanline and `wait` is [`WAIT`] throughout, so
/// the memo is keyed by key and path alone.
pub struct Memo<F> {
    inner: F,
    answers: HashMap<(String, Option<String>), Answer>,
}

impl<F: Fetch> Memo<F> {
    pub fn new(inner: F) -> Self {
        Self {
            inner,
            answers: HashMap::new(),
        }
    }

    /// The fetch this memo reads through.
    pub fn inner(&self) -> &F {
        &self.inner
    }

    /// How many distinct `(key, path)` pairs the render asked for.
    pub fn asked(&self) -> usize {
        self.answers.len()
    }
}

impl<F: Fetch> Fetch for Memo<F> {
    fn get(
        &mut self,
        key: &str,
        path: Option<&str>,
        force: bool,
        wait: Wait,
    ) -> Result<Option<Got>, FetchError> {
        let at = (key.to_string(), path.map(str::to_string));
        if let Some(answer) = self.answers.get(&at) {
            return answer.clone().map_err(FetchError::Rejected);
        }
        let facet = key::head_of(key).contains(':');
        let answer = match self.inner.get(key, path, force, wait) {
            Ok(got) if !facet => Ok(got.map(|got| Got {
                data: got.data.map(sanitize_value),
                ..got
            })),
            Ok(got) => Ok(got),
            Err(FetchError::Rejected(why)) => Err(why),
            Err(transport) => return Err(transport),
        };
        self.answers.insert(at, answer.clone());
        answer.map_err(FetchError::Rejected)
    }

    fn memo(&mut self, write: &MemoWrite) -> Result<(), FetchError> {
        self.inner.memo(write)
    }
}

impl<F: Store> Store for Memo<F> {
    fn put(&mut self, key: &str, data: Value, ttl: Option<&str>, path: Option<&str>) -> bool {
        self.inner.put(key, data, ttl, path)
    }
}

/// Every string in `value`, text-sanitised.
pub fn sanitize_value(value: Value) -> Value {
    match value {
        Value::String(s) => Value::String(ansi::sanitize_text(&s)),
        Value::Array(items) => Value::Array(items.into_iter().map(sanitize_value).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, sanitize_value(v)))
                .collect(),
        ),
        other => other,
    }
}

// ─── MapDaemon ──────────────────────────────────────────────────────────────

/// A daemon held in memory, for tests: each provider's data, template tree
/// and macro libraries, answered as the daemon answers (the same tree at
/// every path), and every put recorded.
#[derive(Default)]
pub struct MapDaemon {
    /// Each provider's data. A `null` is absent, as in the daemon.
    pub data: Map<String, Value>,
    /// Each provider's template tree (`[client.providers.<p>] template.*`).
    pub templates: Map<String, Value>,
    /// Each provider's macro libraries (`[client.providers.<p>] macro.*`).
    pub macros: Map<String, Value>,
    /// Every put, in call order: `(key, data, path)`.
    pub puts: Vec<(String, Value, Option<String>)>,
    /// Every get, in call order.
    pub gets: Vec<String>,
    /// Every memo written back, in call order.
    pub memos: Vec<MemoWrite>,
}

impl MapDaemon {
    /// A daemon holding one provider's data.
    pub fn with(provider: &str, data: Value) -> Self {
        let mut daemon = Self::default();
        daemon.data.insert(provider.to_string(), data);
        daemon
    }
}

impl Fetch for MapDaemon {
    fn get(
        &mut self,
        key: &str,
        _path: Option<&str>,
        _force: bool,
        _wait: Wait,
    ) -> Result<Option<Got>, FetchError> {
        self.gets.push(key.to_string());
        let (head, address) = key::split_key(key).map_err(FetchError::Rejected)?;
        let segments: Vec<String> = key::segments(&address)
            .into_iter()
            .map(|s| s.into_owned())
            .collect();
        let (provider, facet) = head.split_once(':').unwrap_or((head, ""));
        let (data, template, rest) = match facet {
            "template" => (
                walk_data(self.templates.get(provider), &segments),
                None,
                None,
            ),
            "macro" => (walk_data(self.macros.get(provider), &segments), None, None),
            "" => {
                let (template, rest) = walk_template(self.templates.get(provider), &segments);
                (
                    walk_data(self.data.get(provider), &segments),
                    template,
                    rest,
                )
            }
            other => return Err(FetchError::Rejected(format!("no facet :{other} here"))),
        };
        if data.is_none() && template.is_none() {
            return Ok(None);
        }
        let age_ms = data.as_ref().map(|_| 0);
        Ok(Some(Got {
            data,
            template,
            rest,
            memo: None,
            age_ms,
            stale: age_ms.map(|_| false),
        }))
    }

    fn memo(&mut self, write: &MemoWrite) -> Result<(), FetchError> {
        self.memos.push(write.clone());
        Ok(())
    }
}

impl Store for MapDaemon {
    fn put(&mut self, key: &str, data: Value, _ttl: Option<&str>, path: Option<&str>) -> bool {
        self.puts
            .push((key.to_string(), data.clone(), path.map(str::to_string)));
        self.data.insert(key.to_string(), data);
        true
    }
}

/// No daemon at all: every read is a transport failure, every put fails.
pub struct NoDaemon;

impl Fetch for NoDaemon {
    fn get(
        &mut self,
        _: &str,
        _: Option<&str>,
        _: bool,
        _: Wait,
    ) -> Result<Option<Got>, FetchError> {
        Err(FetchError::Transport(CombError::DaemonNotRunning))
    }

    fn memo(&mut self, _: &MemoWrite) -> Result<(), FetchError> {
        Err(FetchError::Transport(CombError::DaemonNotRunning))
    }
}

impl Store for NoDaemon {
    fn put(&mut self, _: &str, _: Value, _: Option<&str>, _: Option<&str>) -> bool {
        false
    }
}

/// The data at `segments` below `v`: `null` is absent, at any depth.
pub fn walk_data(v: Option<&Value>, segments: &[String]) -> Option<Value> {
    let mut v = v?;
    for s in segments {
        v = match v {
            Value::Object(m) => m.get(s)?,
            Value::Array(a) => a.get(key::array_index(s, a.len())?)?,
            _ => return None,
        };
    }
    without_nulls(v)
}

/// The template in effect at `segments` below a template tree: the node
/// there, or the string leaf met on the way with the address left over.
pub fn walk_template(tree: Option<&Value>, segments: &[String]) -> (Option<Value>, Option<String>) {
    let Some(mut v) = tree else {
        return (None, None);
    };
    for (i, s) in segments.iter().enumerate() {
        match v {
            Value::Object(m) => match m.get(s) {
                Some(next) => v = next,
                None => return (None, None),
            },
            Value::String(_) => {
                return (Some(v.clone()), Some(key::format_address(&segments[i..])));
            }
            _ => return (None, None),
        }
    }
    match v {
        Value::String(_) | Value::Object(_) => (Some(v.clone()), None),
        _ => (None, None),
    }
}

/// `v` as the daemon serves data: `null` is absent, so it is dropped from
/// objects and arrays, and a `null` itself is nothing.
pub fn without_nulls(v: &Value) -> Option<Value> {
    match v {
        Value::Null => None,
        Value::Object(m) => Some(Value::Object(
            m.iter()
                .filter_map(|(k, v)| without_nulls(v).map(|v| (k.clone(), v)))
                .collect(),
        )),
        Value::Array(a) => Some(Value::Array(a.iter().filter_map(without_nulls).collect())),
        other => Some(other.clone()),
    }
}
