//! Video files: writing and checking recordings, and cutting clips out of them.

mod clip;
mod frames;
pub mod mp4;

pub use clip::{Clip, Source};
pub use frames::{Run, Stored};
