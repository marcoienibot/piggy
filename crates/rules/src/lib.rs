//! Everything Piggy knows about the platforms it publishes to: the [catalog] of platforms and
//! their rules, how each one [counts](count()) characters, a [check()] of a whole post, and the
//! [form()] for its settings.
//!
//! There is no I/O here. The server uses this crate directly and the browser uses it as WASM, so
//! that the counter a user sees offline is the check that the server applies.

pub mod bluesky;
pub mod catalog;
mod check;
mod count;
mod links;
mod rules;
mod settings;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use catalog::{CATALOG, find};
pub use check::{Code, Media, Post, Problem, Report, Segment, Severity, check};
pub use count::{Counting, TextCount, count};
pub use links::address;
pub use rules::*;
pub use settings::{Field, clean, form, is_offered};
