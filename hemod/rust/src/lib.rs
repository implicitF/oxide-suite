//! Precompiled headers for each package on Gentoo. `hemod-plan` builds them, and
//! `hemocc++` uses them. See docs/PLAN.md.

// Structures for the C library are written out here, and only fit its 64 bit version.
#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
compile_error!("hemod is only for 64 bit Linux");

pub mod key;
pub mod planner;
pub mod reads;
pub mod sha256;
pub mod sys;
