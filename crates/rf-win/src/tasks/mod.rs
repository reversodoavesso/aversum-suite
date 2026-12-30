//! What is running and what it costs, for the task manager. None of it needs an administrator, and nothing here is asked for between
//! two readings: the one who looks calls. Off the interface thread.

pub mod network;
pub mod processes;
pub mod services;
pub mod startup;
pub mod system;
