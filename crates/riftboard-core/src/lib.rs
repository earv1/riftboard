//! `riftboard-core` — pure, sans-I/O, wasm32-safe kanban domain model for riftboard.
//!
//! Zero filesystem I/O, zero async runtime, zero wall-clock calls (callers pass explicit
//! `now_ms` / `now_iso` timestamps). Compiles identically for native targets (`riftboard-tui`)
//! and `wasm32-unknown-unknown`.

pub mod assignee;
pub mod board_format;
pub mod capture;
pub mod decisions;
pub mod reload;
pub mod seen;
pub mod subtasks;
pub mod tags;
pub mod views;
