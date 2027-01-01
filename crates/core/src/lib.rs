//! mydive core: everything that knows neither the operating system nor the model.
//!
//! The agent loop ([`agent::run_task`]) talks to the desktop only through [`platform::Platform`]
//! and to the model only through [`provider::Provider`]. Porting mydive to another OS means
//! writing a `Platform` with its [`os::Os`]; adding a model vendor means writing a `Provider`.

pub mod action;
pub mod agent;
pub mod executor;
pub mod far;
pub mod keys;
mod names;
pub mod notice;
pub mod os;
pub mod platform;
pub mod prompts;
pub mod provider;
pub mod region;
pub mod run_lock;
pub mod screen;
pub mod scripts;
pub mod ui;

pub use action::{Action, ActionResult, Button, Direction, PlannedAction, Point};
pub use agent::{
    Alone, AtLimit, Event, Guide, Previous, RunOptions, RunResult, RunStatus, run_task,
};
pub use executor::{Choice, ConfirmMode, Confirmer, Executor, ExecutorOptions, TakeoverMode};
pub use notice::Notice;
pub use os::Os;
pub use platform::{Platform, UiTarget, WindowSig};
pub use provider::{Decision, Provider, Usage};
pub use run_lock::RunLock;
pub use screen::{Screen, Shot, Waited};
