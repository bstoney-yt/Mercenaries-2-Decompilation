//! Online co-op: two players, each in their own copy of the game, on the
//! same island.
//!
//! - [`proto`]: the messages and how they are written.
//! - [`invite`]: the code and link a host sends a friend.
//! - [`interp`]: playing the other hero back smoothly.
//! - [`session`]: the connection itself, on a thread of its own.
//! - [`wire`]: the 360's own bit stream and replicator channels, ported
//!   from the Xbox 360 code.
//!
//! Invented transport: the 360 sent its packets over Xbox Live's XNet
//! secure links. Here an iroh QUIC link (NAT traversal, encryption)
//! stands in for XNet (Brendan's choice, 2026-12-12). It is only the
//! pipe. What goes over it, and which side controls what, moves to the
//! 360's rules (`wire`, then the session and replication pieces).
//! [`proto`] and the authority split in [`session`] are invented and are
//! replaced as those pieces land.
//!
//! Only our own code goes over the wire or into the download: each game
//! reads the island from its own player's install.

pub mod interp;
pub mod invite;
pub mod proto;
pub mod session;
pub mod wire;

pub use interp::{Playback, Pose};
pub use invite::{Invite, InviteError};
pub use proto::{Gait, Hello, HeroState, Msg};
pub use session::{Event, Options, Session};
