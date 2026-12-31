//! On-device speech to text and text to speech.
//!
//! Load a [`Model`], open a [`Session`] from it, push audio or text in, read [`Event`]s out.
#![forbid(unsafe_code)]

#[cfg(feature = "tinyasr")]
mod audio;
pub mod catalogue;
mod engines;
mod error;
mod event;
mod model;
mod session;
pub mod task;
#[cfg(feature = "tinyasr")]
mod vad;

pub use error::{Error, ErrorCode, Result};
pub use event::{Event, Word};
pub use model::{CleanOptions, ListenOptions, Model, SpeakOptions};
pub use session::{Next, Session};
