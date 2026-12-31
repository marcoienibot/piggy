//! Everything Piggy knows about the platforms it publishes to: the [catalog] of platforms and
//! their rules, how each one [counts](count()) characters, a [check()] of a whole post, the
//! [form()] for its settings, which channels are the [same accounts](same_accounts()), and what the
//! address book makes of [the names in a text](write_out()).
//!
//! There is no I/O here. The server uses this crate directly and the browser uses it as WASM, so
//! that the counter a user sees offline is the check that the server applies.

mod accounts;
pub mod bluesky;
pub mod catalog;
mod check;
mod count;
mod links;
mod people;
mod rules;
mod settings;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use accounts::{Account, same_accounts};
pub use catalog::{CATALOG, find};
pub use check::{Code, Media, Post, Problem, Report, Segment, Severity, check};
pub use count::{Counting, TextCount, count};
pub use links::address;
pub use people::{
    Mention, Person, Written, example_tag, is_name, is_same_name, names, network, write_out,
};
pub use rules::*;
pub use settings::{Field, clean, form, is_offered};
