//! # Even More Music Games (EMMG)
//!
//! A modular, high-performance rhythm game and chart editor written in Rust using GPUI.
//! Licensed under Apache-2.0.

pub mod audio;
pub mod core;
pub mod editor;
pub mod engine;
pub mod ui;

// Primary re-export of core domain models
pub use core::*;
pub use audio::AudioEngine;
pub use editor::EditorState;
pub use engine::VerticalLaneState;
pub use ui::AppRouter;
