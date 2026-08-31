//! The CSS-subset style engine (spec §4). Submodules are added task by
//! task: `value` (types and per-property parsing), `select` (selectors),
//! `container` (`@container` conditions) and `parse` (the stylesheet
//! driver) are done; `cascade` — resolving a `Stylesheet` plus inline
//! styles into one computed style per node — is the one piece still
//! pending.

pub mod container;
pub mod parse;
pub mod select;
pub mod value;
