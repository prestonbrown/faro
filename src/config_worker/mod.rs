use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::Context;
use notify::Watcher;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{self, UnboundedReceiver};
use wgpu::Backends;

use crate::ipc::Style;

mod file;
mod types;
mod watch;

pub use file::*;
pub use types::*;
pub use watch::*;
