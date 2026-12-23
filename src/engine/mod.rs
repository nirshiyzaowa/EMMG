//! # EMMG Engine Subsystem
//!
//! Provides the vertical scrolling 4K and 7K gameplay engine, tap and hold note state machines,
//! and real-time input event dispatchers.

pub mod input;
pub mod lane;
pub mod note;
pub mod state;

pub use input::InputEngine;
pub use lane::LaneConfig;
pub use note::{HoldState, SimNote};
pub use state::{TriggeredHitsound, VerticalLaneState};
