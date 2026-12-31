//! On-device speech to text and text to speech.
//!
//! [`Model::transcribe`] takes audio and returns words; [`Model::synthesize`] takes text and returns audio. For live
//! use a [`Session`] gives the same piece by piece.
//!
//! Nothing is implicit: every option is required, nothing is read from the environment, and whatever falls short of
//! failure is a [`Warning`].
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
pub use event::{Event, Warning, WarningCode, Word};
pub use model::{CleanOptions, ListenOptions, Model, SpeakOptions, Speech, Transcript};
pub use session::{Next, Session};
