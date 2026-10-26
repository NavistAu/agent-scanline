//! Every template a render draws — each `<widget>` with a template and each
//! `<text>` template — resolved by `libbeachcomber::resolve`, the one
//! resolver `comb get` uses, so a widget renders here exactly as
//! `comb get scanline.<widget>` prints it at the same width.
//!
//! The resolver reads through [`Local`], scanline's [`Fetch`]
//! (scanline-one-tree §6.3):
//!
//! - `scanline:template` and `scanline:macro` are read once per render, and
//!   every `scanline.*` key is answered in process: the data from the
//!   render's own put payload, the template half walked out of that tree, as
//!   the daemon would answer. scanline's own data never round-trips, and the
//!   put is write-only.
//! - The groups no width changes ([`SHARED`]) are resolved once per render
//!   and answered as plain data from then on.
//! - Everything else goes to the render's [`Memo`](crate::comb::Memo): one
//!   round trip per distinct key for the whole render.
//!
//! A widget's width reaches its template as `env.SCANLINE_WIDTH`; the rest of
//! `env` is this process's environment (`TERM`/`COLORTERM` set the colour
//! depth). `now()` is the render's clock, the one the natives read.

use crate::ansi;
use crate::comb::{self, WAIT, walk_data, walk_template};
use libbeachcomber::Wait;
use libbeachcomber::render::{Format, render_value};
use libbeachcomber::resolve::{
    self, Fetch, FetchError, Got, Inputs, MemoWrite, ResolveError, Slot,
};
use libbeachcomber::{eval, key};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::time::SystemTime;

/// The `scanline` groups no widget's width changes, which a render resolves
/// once and answers as data after: the palette, the status-page constants
/// and the usage windows. A shared group must not read `env.SCANLINE_WIDTH`;
/// it is resolved with none.
pub const SHARED: &[&str] = &["theme", "status_page", "calc.windows"];

/// The provider scanline publishes its own facts under.
const SCANLINE: &str = "scanline";

/// The variable a widget reads its solved width from, scanline's to set.
const WIDTH: &str = "SCANLINE_WIDTH";

/// One render's templates: the resolver's inputs and scanline's fetch.
pub struct Templates<'a> {
    fetch: Local<'a>,
    /// The environment every resolution reads, sanitised: the process's
    /// whole environment, which is also what an `exec()` child runs with. A
    /// widget's own width is set in it for that widget's resolution only.
    env: HashMap<String, String>,
    /// The directory every read addresses: the activity locus root.
    path: String,
    now: SystemTime,
    /// Whether a widget template may call `exec()`. A `<text>` template never
    /// may.
    allow_exec: bool,
}

impl<'a> Templates<'a> {
    /// Reads `scanline:template` and `scanline:macro` through `daemon` (the
    /// render's memo), and resolves the [`SHARED`] groups. `payload` is the
    /// render's put, every `scanline.*` read's data; `env` the process
    /// environment.
    pub fn new(
        daemon: &'a mut dyn Fetch,
        payload: &Value,
        path: &str,
        env: HashMap<String, String>,
        now: SystemTime,
        allow_exec: bool,
    ) -> Self {
        let tree = comb::read(&mut *daemon, "scanline:template", Some(path)).unwrap_or_default();
        let macros = comb::read(&mut *daemon, "scanline:macro", Some(path)).unwrap_or_default();
        let mut templates = Self {
            fetch: Local {
                daemon,
                tree,
                macros,
                payload: comb::sanitize_value(comb::without_nulls(payload).unwrap_or_default()),
                shared: Vec::new(),
            },
            env: env
                .into_iter()
                .filter(|(k, _)| k != WIDTH)
                .map(|(k, v)| (k, ansi::sanitize_text(&v)))
                .collect(),
            path: path.to_string(),
            now,
            allow_exec,
        };
        for group in SHARED {
            let key = key::push(SCANLINE, group);
            match templates.resolve(&key, None) {
                Ok(Some(value)) => {
                    let at = group.split('.').map(str::to_string).collect();
                    templates.fetch.shared.push((at, value));
                }
                Ok(None) => {}
                Err(e) => crate::debug_log!("template: {key}: {e}"),
            }
        }
        templates
    }

    /// Whether `src` has a template (a failed read is none), and if so
    /// whether drawing it may read its width: the template names
    /// `SCANLINE_WIDTH`, or imports a macro library, which may.
    pub fn reads_width(&mut self, src: &str) -> Option<bool> {
        let template = self.node(src).ok()??.template?;
        let mut texts = Vec::new();
        strings(&template, &mut texts);
        Some(
            texts
                .iter()
                .any(|t| t.contains(WIDTH) || !eval::imports(t).is_empty()),
        )
    }

    /// The node at `src` as the daemon holds it, with no template rendered:
    /// what a widget with no template draws from.
    pub fn node(&mut self, src: &str) -> Result<Option<Got>, FetchError> {
        let path = self.path.clone();
        self.fetch.get(src, Some(&path), false, WAIT)
    }

    /// `src` resolved, as `comb get` prints it with `SCANLINE_WIDTH` set to
    /// `width` (unset with none): `Ok(None)` is absent.
    pub fn widget(
        &mut self,
        src: &str,
        width: Option<usize>,
    ) -> Result<Option<Value>, ResolveError> {
        self.resolve(src, width)
    }

    /// A `<text>` template rendered to one row of plain text: never `exec()`,
    /// every control character stripped, a newline a space. A ref the
    /// daemon could not be asked about is missing, as any missing ref is:
    /// text is filled in, and a statusline never aborts over an outage.
    pub fn text(&mut self, template: &str) -> Result<String, String> {
        let inputs = inputs(&self.path, &self.env, self.now, false);
        let mut fetch = OutageIsMiss(&mut self.fetch);
        let value = resolve::eval_with(template, "<text>", &inputs, &mut fetch, &Map::new())
            .map_err(|e| e.to_string())?;
        Ok(ansi::sanitize_text(
            &as_text(value.as_ref()).replace('\n', " "),
        ))
    }

    /// One resolution of `key`, with the width in `env` when there is one.
    /// The width is set in place and taken out after: every resolution copies
    /// the environment already, and it is not copied again here.
    fn resolve(&mut self, key: &str, width: Option<usize>) -> Result<Option<Value>, ResolveError> {
        if let Some(width) = width {
            self.env.insert(WIDTH.to_string(), width.to_string());
        }
        let inputs = inputs(&self.path, &self.env, self.now, self.allow_exec);
        let resolved = resolve::resolve(key, &inputs, &mut self.fetch);
        self.env.remove(WIDTH);
        resolved
    }
}

/// What every resolution of a render reads: its directory, environment and
/// clock. Nothing is forced, and a read waits [`WAIT`] at most.
fn inputs<'e>(
    path: &'e str,
    env: &'e HashMap<String, String>,
    now: SystemTime,
    allow_exec: bool,
) -> Inputs<'e> {
    Inputs {
        cwd: path,
        env,
        slot: Slot::Path(path.to_string()),
        force: false,
        wait: WAIT,
        allow_exec,
        now,
    }
}

/// Every string in a template tree: a leaf's text, or each leaf's of a group.
fn strings<'v>(template: &'v Value, out: &mut Vec<&'v str>) {
    match template {
        Value::String(text) => out.push(text),
        Value::Object(tree) => tree.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// Whether a `<text>` body is a template rather than literal text: it opens
/// a tag. Literal text is drawn as written.
pub fn is_template(text: &str) -> bool {
    ["{{", "{%", "{#"].iter().any(|t| text.contains(t))
}

/// A resolved value as one string: a string as itself, anything else as
/// `comb get` prints it (`address=value` lines for a container, without the
/// last line's newline), absent as nothing.
pub fn as_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        other => {
            let mut text = render_value("", other, Format::Text);
            if text.ends_with('\n') {
                text.pop();
            }
            text
        }
    }
}

/// A [`Fetch`] that answers a transport failure as a miss: what a `<text>`
/// template reads through.
struct OutageIsMiss<'f>(&'f mut dyn Fetch);

impl Fetch for OutageIsMiss<'_> {
    fn get(
        &mut self,
        key: &str,
        path: Option<&str>,
        force: bool,
        wait: Wait,
    ) -> Result<Option<Got>, FetchError> {
        match self.0.get(key, path, force, wait) {
            Err(FetchError::Transport(_)) => Ok(None),
            other => other,
        }
    }

    fn memo(&mut self, write: &MemoWrite) -> Result<(), FetchError> {
        match self.0.memo(write) {
            Err(FetchError::Transport(_)) => Ok(()),
            other => other,
        }
    }
}

/// scanline's [`Fetch`]: `scanline` in process, everything else through the
/// render's memo. See the module doc.
struct Local<'a> {
    daemon: &'a mut dyn Fetch,
    /// `scanline:template`, read once: the template tree.
    tree: Value,
    /// `scanline:macro`, read once: the macro libraries.
    macros: Value,
    /// The render's put: what `scanline.*` holds as data.
    payload: Value,
    /// The [`SHARED`] groups resolved so far, by address.
    shared: Vec<(Vec<String>, Value)>,
}

impl Fetch for Local<'_> {
    fn get(
        &mut self,
        key: &str,
        path: Option<&str>,
        force: bool,
        wait: Wait,
    ) -> Result<Option<Got>, FetchError> {
        let (head, address) = key::split_key(key).map_err(FetchError::Rejected)?;
        let segments: Vec<String> = key::segments(&address)
            .into_iter()
            .map(|s| s.into_owned())
            .collect();
        let (data, template, rest) = match head {
            SCANLINE => match self.shared.iter().find(|(at, _)| segments.starts_with(at)) {
                Some((at, value)) => (walk_data(Some(value), &segments[at.len()..]), None, None),
                None => {
                    let (template, rest) = walk_template(Some(&self.tree), &segments);
                    (walk_data(Some(&self.payload), &segments), template, rest)
                }
            },
            "scanline:template" => (walk_data(Some(&self.tree), &segments), None, None),
            "scanline:macro" => (walk_data(Some(&self.macros), &segments), None, None),
            _ => return self.daemon.get(key, path, force, wait),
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

    /// scanline's own keys have no daemon-side memo to write: drop them.
    fn memo(&mut self, write: &MemoWrite) -> Result<(), FetchError> {
        match key::split_key(&write.key) {
            Ok((head, _)) if head == SCANLINE || head.starts_with("scanline:") => Ok(()),
            _ => self.daemon.memo(write),
        }
    }
}
