//! The 360's own network format: the bit stream and the replicator's
//! channels. Ported from the Xbox 360 code (see each module's notes).
//! These rules run on top of the iroh link, which stands in for XNet.
//!
//! - [`bits`]: values packed into little-endian 32-bit words, with one
//!   serializer body for sizing, writing and reading.
//! - [`channel`]: per-peer message lists, the 16-bit sequence, at most 8
//!   messages a write, acks and resends.

pub mod bits;
pub mod channel;

pub use bits::{BitReader, BitWriter, Stream, bits_for};
pub use channel::{Body, Channel, Kind};
