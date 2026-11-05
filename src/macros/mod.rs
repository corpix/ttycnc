mod runtime;

pub use runtime::{Request, Running, start};

mod windows;
pub use windows::{Reply, Value, Widget, Window};

pub mod catalog;

pub const PROBE_Z: &str = include_str!("../../macros/probe-z.rhai");

pub const PROBE_CIRCLE: &str = include_str!("../../macros/probe-circle.rhai");
