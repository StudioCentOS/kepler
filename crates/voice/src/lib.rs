//! Talk to the computer.
//!
//! A person says the wake name or taps a key and speaks. The speech is recognised on this machine, the
//! text goes to one agent that acts through tools, and the answer is spoken. Audio never leaves the
//! machine; the text of a request does, to the agent the owner chose.
//!
//! The rules are here and are pure: when to listen ([`session`]), what counts as the wake name and as a
//! yes ([`words`]), which tool calls run, ask or are refused ([`gate`]). The models are behind the
//! `engines` feature, so the rules are tested without them.

pub mod audio;
pub mod brain;
pub mod config;
pub mod gate;
pub mod hands;
pub mod kokoro;
pub mod peer;
pub mod phrase;
pub mod program;
pub mod safe;
pub mod session;
pub mod speech;
pub mod words;

#[cfg(feature = "engines")]
pub mod engines;
