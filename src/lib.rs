#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

#[macro_use]
mod say;
pub mod config_worker;
pub mod daemon;
pub mod draw;
pub mod fs_util;
pub mod gui;
pub mod gui_state;
pub mod icon_helper;
pub mod image_resizer;
pub mod ipc;
pub mod launch;
pub mod memory;
pub mod paths;
pub mod preview_queue;
pub mod raster_pool;
pub mod renderer;
pub mod repaint;
pub mod sched;
pub mod setup;
pub mod theme;
pub mod timer;
pub mod wayland_client;
pub mod wayland_client_event;
