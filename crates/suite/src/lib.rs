//! What every app of the suite does besides its look. See `docs/dev-kit.md`.
//!
//! A part of the suite is a view plus a list of actions. A button, a shortcut and a program all send the same action
//! through [`Part`], and its risk is declared once. Views read the state and never change it.
//!
//! Agents come in through [`door`], and only where the user allowed it.

#[macro_use]
extern crate lang;

mod act;
mod consent;
pub mod common;
mod desk;
pub mod door;
mod host;
mod part;
mod place;
pub mod prelude;
pub mod updates;

pub use consent::shown_whole;
pub use desk::{Desk, attend};
pub use act::{Caller, CliCall, Command, Outcome, Refusal, Risk, later, parse_cli_do};
pub use host::{close, column, open, page, run};
pub use place::{Place, change_kept, keep, kept};
pub use part::{Entry, check_desk, Group, Info, Kind, Note, Part, failed, job, pick, press};
