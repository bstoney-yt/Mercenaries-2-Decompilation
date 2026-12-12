//! One replicator channel: queued messages for each of two peers, framed
//! with a 16-bit sequence and resent until acknowledged.
//!
//! From the 360 code (channel "briefing", vtable 0x820EEE08; all 17
//! channels share the layout, see docs/fidelity/net-replication-channels.md):
//! - Each channel keeps two peer slots (0x11A0 bytes each). A slot holds a
//!   32-entry outgoing list, a 32-entry incoming list, a 32-entry ring of
//!   received sequences waiting to be acknowledged, and a 32-entry
//!   "seen" ring of (time, sequence).
//! - **WriteNew** (vtable +0x30, 0x82477E00):
//!   - It writes `u16` sequence (the peer's counter plus one), then the
//!     message count in `bits_for(8)` = 4 bits, then that many bodies.
//!   - It takes at most 8 messages, or the caller's limit, that do not yet
//!     carry the sent flag 0x8000.
//!   - Each message written takes the sequence, the sent flag, the send
//!     time, and a resend time of now + 20 ticks.
//!   - An unreliable channel (kind 2) takes messages off the head of the
//!     list instead and keeps nothing.
//! - **WriteResends** (+0x34, 0x82478460):
//!   - It finds the lowest sequence among sent messages whose resend time
//!     has passed (and is above 0).
//!   - It writes that sequence again with every due message of that
//!     sequence, at most 8.
//!   - Those messages are stamped with resend time = trunc(now + 20).
//! - **The read side** of both:
//!   - Ordered kinds (0 and 4) expect the last delivered sequence + 1,
//!     stepping past sequences already in the incoming list. The other
//!     kinds expect the last in-order sequence + 1.
//!   - A batch with the expected sequence is accepted.
//!   - A lower sequence, or one already held, is a duplicate: its bodies
//!     are read and dropped.
//!   - A higher one is a future batch. Its bodies are kept only while the
//!     incoming list has at least 9 free entries.
//!   - Every accepted, nonzero sequence is noted for acknowledging, and
//!     duplicates are acknowledged again.
//! - **SerializeAcks** (+0x38, 0x82478AC8):
//!   - It writes a flag bit. When the ring is not empty: the count of acks
//!     to send in 8 bits, then each sequence in 16 bits, popped oldest
//!     first.
//!   - With no bit budget given the count is at most 16. With a budget it
//!     is one per 25 bits after the first 25.
//!   - The sender drops every outgoing message carrying an acknowledged
//!     sequence.
//! - **Update** (+0x24, 0x82478E30): adds dt to the channel clock. The
//!   newest "seen" entry is dropped once it is more than 500 ticks old,
//!   one per update.
//! - **Delivery** (0x82450FA8): round-robin over the two peers. Ordered
//!   kinds hand over only the message with the next sequence. The other
//!   kinds hand over the head of the list.
//! - **Time:**
//!   - Game_FrameUpdate (0x8221E340) passes NetSession_Pump the frame time
//!     × 60.0 (0x82B7D884), so the channel clock counts 60 Hz ticks.
//!   - Resend after 20 ticks (0x820BB204), about 1/3 s. Seen entries live
//!     500 ticks (0x82B7D80C), about 8.3 s.
//!
//! Inferred:
//! - That the frame time handed to the pump is in seconds.
//! - The role of channel field +0x0C. It is "which side writes":
//!   - 0: both sides write.
//!   - 1: only side 1 writes; side 0 skips writing and side 1 skips
//!     reading.
//!   - 2: only side 0 writes, the mirror of 1.
//!
//! Which side is the host is not mapped yet.

use super::bits::{Stream, bits_for};

/// Entries in each list and ring.
pub const LIST_CAP: usize = 32;
/// Most messages one write carries (also the count field's range).
pub const MAX_PER_WRITE: usize = 8;
/// Ticks before an unacknowledged message is sent again (0x820BB204).
pub const RESEND_TICKS: f32 = 20.0;
/// Ticks a "seen" entry lives (0x82B7D80C, set per peer slot).
pub const SEEN_TTL_TICKS: f32 = 500.0;
/// The net clock runs at frame seconds × 60 (0x82B7D884).
pub const TICKS_PER_SECOND: f32 = 60.0;
/// Free incoming entries a future batch needs to be kept.
const FUTURE_ROOM: usize = 9;

/// Channel field +0x10: how a channel delivers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 0: reliable, handed over in sequence order (most channels).
    Ordered = 0,
    /// 1: reliable, handed over as it comes, with out-of-order batches
    /// remembered in the seen ring ("dynamic tree").
    Unordered = 1,
    /// 2: fire and forget, never resent ("ai").
    Unreliable = 2,
    /// 3: each accepted message clears what was waiting (no shipped
    /// channel uses it).
    Latest = 3,
    /// 4: as 0 ("buffered").
    Buffered = 4,
}

impl Kind {
    fn ordered(self) -> bool {
        matches!(self, Kind::Ordered | Kind::Buffered)
    }
}

/// The 17 channels in constructor order (0x824729C8): name, kind, which
/// side writes (+0x0C) and the field at +0x04 (2.0, 4.0, 3.0, 5.0 or
/// 1.0; not mapped yet, perhaps a priority).
pub const CHANNELS: [(&str, Kind, u8, f32); 17] = [
    ("briefing", Kind::Ordered, 0, 2.0),
    ("scripted", Kind::Ordered, 0, 1.0),
    ("hudmsg", Kind::Ordered, 0, 1.0),
    ("layer", Kind::Ordered, 0, 4.0),
    ("ai", Kind::Unreliable, 0, 1.0),
    ("buffered", Kind::Buffered, 0, 1.0),
    ("marker", Kind::Ordered, 0, 1.0),
    ("dynamic obj", Kind::Ordered, 1, 3.0),
    ("gameplay", Kind::Ordered, 0, 5.0),
    ("dynamic tree", Kind::Unordered, 0, 1.0),
    ("initialize", Kind::Ordered, 0, 1.0),
    ("melee", Kind::Ordered, 0, 1.0),
    ("inventory", Kind::Ordered, 0, 1.0),
    ("objective", Kind::Ordered, 0, 1.0),
    ("reporting", Kind::Ordered, 0, 1.0),
    ("dangerous bld", Kind::Ordered, 0, 1.0),
    ("support", Kind::Ordered, 0, 1.0),
];

/// A message body: one function for sizing, writing and reading. Returns
/// false when the body cannot be written or read.
pub trait Body: Clone + Default {
    fn serialize(&mut self, s: &mut Stream) -> bool;
}

#[derive(Clone, Debug)]
struct Entry<M> {
    seq: u16,
    /// The 0x8000 flag: written at least once, waiting for its ack.
    sent: bool,
    sent_at: f32,
    resend_at: f32,
    body: M,
}

/// A 32-entry ring that refuses a value it already holds and stops
/// taking values once full (0x82492108, 0x82492230).
#[derive(Clone, Debug)]
struct Ring<T> {
    items: [T; LIST_CAP],
    head: usize,
    tail: usize,
    count: usize,
    full: bool,
}

impl<T: Copy + Default> Ring<T> {
    fn new() -> Self {
        Self {
            items: [T::default(); LIST_CAP],
            head: 0,
            tail: 0,
            count: 0,
            full: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.head == self.tail && !self.full
    }

    fn iter(&self) -> impl Iterator<Item = &T> {
        (0..self.count).map(move |i| &self.items[(self.tail + i) % LIST_CAP])
    }

    fn push(&mut self, v: T) {
        if self.full {
            return;
        }
        self.items[self.head] = v;
        self.head = (self.head + 1) % LIST_CAP;
        if self.head == self.tail {
            self.full = true;
        }
        self.count += 1;
    }

    fn pop_oldest(&mut self) -> Option<T> {
        if self.is_empty() {
            return None;
        }
        let v = self.items[self.tail];
        self.full = false;
        self.tail = (self.tail + 1) % LIST_CAP;
        self.count -= 1;
        Some(v)
    }

    fn drop_newest(&mut self) {
        self.full = false;
        self.head = (self.head + LIST_CAP - 1) % LIST_CAP;
        self.count -= 1;
    }

    fn newest(&self) -> Option<&T> {
        (!self.is_empty()).then(|| &self.items[(self.tail + self.count - 1) % LIST_CAP])
    }
}

#[derive(Clone, Debug)]
struct Peer<M> {
    /// Slot byte +0x28: writes need it (true from construction).
    enabled: bool,
    /// Slot byte +0x29: set by OpenPeer; delivery needs it.
    open: bool,
    out: Vec<Entry<M>>,
    inc: Vec<Entry<M>>,
    /// The peer's outgoing sequence counter (channel +0x2368 + 2·peer).
    seq_out: u16,
    /// Last sequence accepted in order (slot +0x3A).
    last_in_order: u16,
    /// Last sequence handed over by ordered delivery (slot +0x40).
    last_delivered: u16,
    /// Received sequences waiting to be acknowledged (+0x1040).
    to_ack: Ring<u16>,
    /// (time, sequence) of future batches (+0x1090).
    seen: Ring<(f32, u16)>,
}

impl<M> Peer<M> {
    fn new() -> Self {
        Self {
            enabled: true,
            open: false,
            out: Vec::with_capacity(LIST_CAP),
            inc: Vec::with_capacity(LIST_CAP),
            seq_out: 0,
            last_in_order: 0,
            last_delivered: 0,
            to_ack: Ring::new(),
            seen: Ring::new(),
        }
    }

    fn holds(&self, seq: u16) -> bool {
        self.inc.iter().any(|e| e.seq == seq)
    }
}

fn push<M>(list: &mut Vec<Entry<M>>, e: Entry<M>) -> bool {
    if list.len() >= LIST_CAP {
        return false;
    }
    list.push(e);
    true
}

/// A channel with its two peer slots.
#[derive(Clone, Debug)]
pub struct Channel<M> {
    pub kind: Kind,
    /// Field +0x0C: 0 both sides write, 1 only side 1, 2 only side 0.
    pub writer: u8,
    /// The channel clock in ticks (+0x14).
    pub now: f32,
    peers: [Peer<M>; 2],
    /// Round-robin cursor for delivery (+0x24).
    cursor: usize,
}

impl<M: Body> Channel<M> {
    pub fn new(kind: Kind, writer: u8) -> Self {
        Self {
            kind,
            writer,
            now: 0.0,
            peers: [Peer::new(), Peer::new()],
            cursor: 0,
        }
    }

    /// The shipped channel at `index` in constructor order.
    pub fn shipped(index: usize) -> Self {
        let (_, kind, writer, _) = CHANNELS[index];
        Self::new(kind, writer)
    }

    /// OpenPeer (+0x40): marks the slot open and clears its lists.
    pub fn open_peer(&mut self, peer: usize) {
        self.peers[peer] = Peer::new();
        self.peers[peer].open = true;
    }

    /// ClosePeer (+0x44).
    pub fn close_peer(&mut self, peer: usize) {
        self.peers[peer] = Peer::new();
    }

    /// Queues a message for a peer. False when the list holds 32 already
    /// (0x824555A8 refuses then).
    pub fn queue(&mut self, peer: usize, body: M) -> bool {
        push(
            &mut self.peers[peer].out,
            Entry {
                seq: 0,
                sent: false,
                sent_at: 0.0,
                resend_at: 0.0,
                body,
            },
        )
    }

    /// Messages for `peer` still to be written or acknowledged.
    pub fn outgoing(&self, peer: usize) -> usize {
        self.peers[peer].out.len()
    }

    /// Update (+0x24): advances the clock by `ticks` and ages the seen
    /// rings.
    pub fn update(&mut self, ticks: f32) {
        self.now += ticks;
        let now = self.now;
        for p in &mut self.peers {
            if let Some(&(t, _)) = p.seen.newest()
                && now - t > SEEN_TTL_TICKS
            {
                p.seen.drop_newest();
            }
        }
    }

    /// True when this side skips this pass (field +0x0C). `side` is the
    /// local role index the 360 passes as the third argument.
    fn skips(&self, side: u8, writing: bool) -> bool {
        match self.writer {
            2 => (side == 1 && writing) || (side == 0 && !writing),
            1 => (side == 0 && writing) || (side == 1 && !writing),
            _ => false,
        }
    }

    /// WriteNew (+0x30) in both directions. `limit` 0 means 8. Returns
    /// false when a body fails.
    pub fn write_new(&mut self, s: &mut Stream, side: u8, peer: usize, limit: usize) -> bool {
        let writing = s.is_writing();
        if self.skips(side, writing) || !self.peers[peer].enabled {
            return true;
        }
        if writing {
            let p = &mut self.peers[peer];
            let unsent = p.out.iter().filter(|e| !e.sent).count();
            if unsent == 0 {
                return true;
            }
            let mut n = if limit == 0 {
                unsent.min(MAX_PER_WRITE)
            } else {
                unsent.min(limit)
            };
            p.seq_out = p.seq_out.wrapping_add(1);
            let seq = p.seq_out;
            s.u16(&mut { seq }, 16);
            let mut count = n as u32;
            s.u32(&mut count, bits_for(MAX_PER_WRITE as u32));
            let (now, kind) = (self.now, self.kind);
            let p = &mut self.peers[peer];
            if kind == Kind::Unreliable {
                while n > 0 && !p.out.is_empty() {
                    let mut e = p.out.remove(0);
                    if !e.body.serialize(s) {
                        return false;
                    }
                    n -= 1;
                }
                return true;
            }
            let mut i = 0;
            while n > 0 {
                let Some(idx) = (i..p.out.len()).find(|&k| !p.out[k].sent) else {
                    break;
                };
                let e = &mut p.out[idx];
                if !e.body.serialize(s) {
                    return false;
                }
                e.seq = seq;
                e.sent = true;
                e.sent_at = now;
                e.resend_at = RESEND_TICKS + now;
                i = idx + 1;
                n -= 1;
            }
            true
        } else {
            self.read_batch(s, peer)
        }
    }

    /// WriteResends (+0x34) in both directions. On the writing side it
    /// returns true only when it wrote a batch.
    pub fn write_resends(&mut self, s: &mut Stream, side: u8, peer: usize) -> bool {
        let writing = s.is_writing();
        if self.skips(side, writing) {
            return true;
        }
        if !self.peers[peer].enabled || self.kind == Kind::Unreliable {
            return true;
        }
        if !writing {
            return self.read_batch(s, peer);
        }
        let now = self.now;
        let p = &mut self.peers[peer];
        let due = |e: &Entry<M>| e.sent && e.resend_at < now;
        let min_seq = p
            .out
            .iter()
            .filter(|e| due(e) && e.resend_at > 0.0 && e.seq != 0)
            .map(|e| e.seq)
            .min();
        let Some(seq) = min_seq else { return false };
        let n = p.out.iter().filter(|e| due(e) && e.seq == seq).count();
        let mut n = n.min(MAX_PER_WRITE);
        s.u16(&mut { seq }, 16);
        let mut count = n as u32;
        s.u32(&mut count, bits_for(MAX_PER_WRITE as u32));
        // The first due message of the batch, then the rest of the batch
        // by sequence alone (0x82491EC0, 0x82492000).
        let mut next = p
            .out
            .iter()
            .position(|e| due(e) && e.resend_at > 0.0 && e.seq == seq);
        while let Some(idx) = next {
            let e = &mut p.out[idx];
            if !e.body.serialize(s) {
                return false;
            }
            e.seq = seq;
            e.sent_at = now;
            e.resend_at = (RESEND_TICKS + now).trunc();
            e.sent = true;
            n -= 1;
            if n == 0 {
                return true;
            }
            next = (idx + 1..p.out.len()).find(|&k| p.out[k].sent && p.out[k].seq == seq);
        }
        false
    }

    fn read_batch(&mut self, s: &mut Stream, peer: usize) -> bool {
        let mut seq = 0u16;
        s.u16(&mut seq, 16);
        let kind = self.kind;
        let now = self.now;
        let p = &mut self.peers[peer];
        let mut dup = false;
        let mut future = false;
        let mut accept = true;
        if kind != Kind::Unreliable {
            let expected = if kind.ordered() {
                let mut x = p.last_delivered.wrapping_add(1);
                while p.holds(x) {
                    x = x.wrapping_add(1);
                }
                x
            } else {
                p.last_in_order.wrapping_add(1)
            };
            if seq == expected {
                p.last_in_order = expected;
            } else {
                if seq < expected || p.holds(seq) {
                    dup = true;
                } else {
                    future = true;
                }
                if LIST_CAP - p.inc.len() < FUTURE_ROOM {
                    accept = false;
                }
            }
            if seq != 0 && accept && !p.to_ack.iter().any(|&q| q == seq) {
                p.to_ack.push(seq);
            }
        }
        let mut count = 0u32;
        s.u32(&mut count, bits_for(MAX_PER_WRITE as u32));
        for _ in 0..count {
            let mut body = M::default();
            if !body.serialize(s) || dup {
                continue;
            }
            let e = Entry {
                seq,
                sent: false,
                sent_at: 0.0,
                resend_at: 0.0,
                body,
            };
            match kind {
                Kind::Ordered | Kind::Buffered => {
                    if accept {
                        push(&mut p.inc, e);
                    }
                }
                Kind::Unordered => {
                    if !p.seen.iter().any(|&(_, q)| q == seq) {
                        push(&mut p.inc, e);
                    }
                }
                Kind::Latest => {
                    p.inc.clear();
                    push(&mut p.inc, e);
                }
                Kind::Unreliable => {
                    push(&mut p.inc, e);
                }
            }
        }
        if kind == Kind::Unordered && future && !p.seen.iter().any(|&(_, q)| q == seq) {
            p.seen.push((now, seq));
        }
        true
    }

    /// SerializeAcks (+0x38). `budget` 0 allows 16 acks; otherwise one
    /// per 25 bits after the first 25.
    pub fn serialize_acks(&mut self, s: &mut Stream, peer: usize, budget: u32) {
        if self.kind == Kind::Unreliable {
            return;
        }
        let writing = s.is_writing();
        let p = &mut self.peers[peer];
        let mut any = writing && !p.to_ack.is_empty();
        s.bool(&mut any);
        if writing {
            if !any {
                return;
            }
            let cap = if budget == 0 {
                16
            } else {
                let mut n = 0usize;
                let mut left = budget.wrapping_sub(25);
                while left != 0 && n < p.to_ack.count {
                    left = left.wrapping_sub(25);
                    n += 1;
                }
                n
            };
            let n = cap.min(p.to_ack.count) as u8;
            s.u8(&mut { n }, 8);
            for _ in 0..n {
                let mut seq = p.to_ack.pop_oldest().unwrap_or(0);
                s.u16(&mut seq, 16);
            }
            return;
        }
        if !any {
            return;
        }
        let mut n = 0u8;
        s.u8(&mut n, 8);
        for _ in 0..n {
            let mut seq = 0u16;
            s.u16(&mut seq, 16);
            if seq != 0 {
                p.out.retain(|e| e.seq != seq);
            }
        }
    }

    /// Delivery (0x82450FA8): the next message ready for the game, and
    /// the peer it came from.
    pub fn deliver(&mut self) -> Option<(usize, M)> {
        for _ in 0..2 {
            if self.cursor > 1 {
                self.cursor = 0;
            }
            let i = self.cursor;
            self.cursor += 1;
            let p = &mut self.peers[i];
            if p.inc.is_empty() || !p.open {
                continue;
            }
            if !self.kind.ordered() {
                return Some((i, p.inc.remove(0).body));
            }
            let next = p.last_delivered.wrapping_add(1);
            if let Some(k) = p.inc.iter().position(|e| e.seq == next) {
                let e = p.inc.remove(k);
                if !p.holds(next) {
                    p.last_delivered = next;
                }
                return Some((i, e.body));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::bits::{BitReader, BitWriter};
    use super::*;

    #[derive(Clone, Debug, Default, PartialEq)]
    struct Msg(u8);

    impl Body for Msg {
        fn serialize(&mut self, s: &mut Stream) -> bool {
            s.u8(&mut self.0, 8);
            true
        }
    }

    fn send(ch: &mut Channel<Msg>, f: impl FnOnce(&mut Channel<Msg>, &mut Stream)) -> Vec<u8> {
        let mut w = BitWriter::new();
        let mut s = Stream::writer(&mut w);
        f(ch, &mut s);
        w.finish()
    }

    fn recv(ch: &mut Channel<Msg>, bytes: &[u8], f: impl FnOnce(&mut Channel<Msg>, &mut Stream)) {
        let mut r = BitReader::new(bytes);
        let mut s = Stream::reader(&mut r);
        f(ch, &mut s);
    }

    fn pair(kind: Kind) -> (Channel<Msg>, Channel<Msg>) {
        let mut a = Channel::new(kind, 0);
        let mut b = Channel::new(kind, 0);
        a.open_peer(0);
        b.open_peer(0);
        (a, b)
    }

    #[test]
    fn a_batch_is_sequence_count_then_bodies() {
        let (mut a, _) = pair(Kind::Ordered);
        a.queue(0, Msg(0xAA));
        a.queue(0, Msg(0x55));
        let bytes = send(&mut a, |c, s| assert!(c.write_new(s, 0, 0, 0)));
        // seq 1 (16 bits) | count 2 (4 bits) | 0xAA | 0x55
        let word = 1u32 | 2 << 16 | 0xAA << 20 | 0x55 << 28;
        let mut want = word.to_le_bytes().to_vec();
        want.extend_from_slice(&[0x05, 0, 0, 0]);
        assert_eq!(bytes, want);
    }

    #[test]
    fn a_write_carries_at_most_eight() {
        let (mut a, _) = pair(Kind::Ordered);
        for i in 0..12 {
            assert!(a.queue(0, Msg(i)));
        }
        let mut sz = Stream::sizer();
        a.write_new(&mut sz, 0, 0, 0);
        assert_eq!(sz.bits, 16 + 4 + 8 * 8);
        // The rest goes in the next batch under the next sequence.
        let mut sz = Stream::sizer();
        a.write_new(&mut sz, 0, 0, 0);
        assert_eq!(sz.bits, 16 + 4 + 4 * 8);
        assert_eq!(a.peers[0].seq_out, 2);
    }

    #[test]
    fn a_list_holds_thirty_two() {
        let (mut a, _) = pair(Kind::Ordered);
        for i in 0..32 {
            assert!(a.queue(0, Msg(i)));
        }
        assert!(!a.queue(0, Msg(99)));
    }

    #[test]
    fn ordered_messages_arrive_in_order_and_acks_clear_the_sender() {
        let (mut a, mut b) = pair(Kind::Ordered);
        a.queue(0, Msg(1));
        let first = send(&mut a, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        a.queue(0, Msg(2));
        let second = send(&mut a, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        // The second batch lands first; it waits for the first.
        recv(&mut b, &second, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        assert_eq!(b.deliver(), None);
        recv(&mut b, &first, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        assert_eq!(b.deliver(), Some((0, Msg(1))));
        assert_eq!(b.deliver(), Some((0, Msg(2))));
        // Both sequences go back as acks; the sender drops both messages.
        let acks = send(&mut b, |c, s| c.serialize_acks(s, 0, 0));
        assert_eq!(a.outgoing(0), 2);
        recv(&mut a, &acks, |c, s| c.serialize_acks(s, 0, 0));
        assert_eq!(a.outgoing(0), 0);
    }

    #[test]
    fn the_ack_block_is_flag_count_then_sequences() {
        let (mut a, mut b) = pair(Kind::Ordered);
        a.queue(0, Msg(7));
        let batch = send(&mut a, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        recv(&mut b, &batch, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        let acks = send(&mut b, |c, s| c.serialize_acks(s, 0, 0));
        // 1 | count 1 << 1 | seq 1 << 9
        let word = 1u32 | 1 << 1 | 1 << 9;
        assert_eq!(acks, word.to_le_bytes().to_vec());
        // Nothing left: a lone zero bit.
        let none = send(&mut b, |c, s| c.serialize_acks(s, 0, 0));
        assert_eq!(none, vec![0, 0, 0, 0]);
    }

    #[test]
    fn an_unacknowledged_batch_is_resent_under_its_own_sequence_after_20_ticks() {
        let (mut a, mut b) = pair(Kind::Ordered);
        a.queue(0, Msg(3));
        let _lost = send(&mut a, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        a.update(19.0);
        let mut sz = Stream::sizer();
        assert!(!a.write_resends(&mut sz, 0, 0));
        a.update(2.0);
        let again = send(&mut a, |c, s| assert!(c.write_resends(s, 0, 0)));
        recv(&mut b, &again, |c, s| {
            c.write_resends(s, 0, 0);
        });
        assert_eq!(b.deliver(), Some((0, Msg(3))));
        // The resend time is truncated: trunc(21 + 20).
        assert_eq!(a.peers[0].out[0].resend_at, 41.0);
    }

    #[test]
    fn a_duplicate_batch_is_dropped_but_acknowledged_again() {
        let (mut a, mut b) = pair(Kind::Ordered);
        a.queue(0, Msg(4));
        let batch = send(&mut a, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        recv(&mut b, &batch, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        assert_eq!(b.deliver(), Some((0, Msg(4))));
        let _ = send(&mut b, |c, s| c.serialize_acks(s, 0, 0));
        recv(&mut b, &batch, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        assert_eq!(b.deliver(), None);
        assert_eq!(b.peers[0].to_ack.count, 1);
    }

    #[test]
    fn unreliable_messages_leave_the_list_when_written() {
        let (mut a, mut b) = pair(Kind::Unreliable);
        a.queue(0, Msg(9));
        let batch = send(&mut a, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        assert_eq!(a.outgoing(0), 0);
        recv(&mut b, &batch, |c, s| {
            c.write_new(s, 0, 0, 0);
        });
        assert_eq!(b.deliver(), Some((0, Msg(9))));
        // No ack block on an unreliable channel.
        let mut sz = Stream::sizer();
        b.serialize_acks(&mut sz, 0, 0);
        assert_eq!(sz.bits, 0);
    }

    #[test]
    fn a_one_way_channel_writes_only_from_its_side() {
        let mut a: Channel<Msg> = Channel::shipped(7); // "dynamic obj", +0x0C = 1
        a.open_peer(0);
        a.queue(0, Msg(1));
        let mut sz = Stream::sizer();
        a.write_new(&mut sz, 0, 0, 0);
        assert_eq!(sz.bits, 0);
        let mut sz = Stream::sizer();
        a.write_new(&mut sz, 1, 0, 0);
        assert_eq!(sz.bits, 16 + 4 + 8);
    }

    #[test]
    fn seen_entries_age_out_after_500_ticks() {
        let (_, mut b) = pair(Kind::Unordered);
        b.peers[0].seen.push((0.0, 5));
        b.update(500.0);
        assert!(!b.peers[0].seen.is_empty());
        b.update(1.0);
        assert!(b.peers[0].seen.is_empty());
    }

    #[test]
    fn the_shipped_table_matches_the_constructor() {
        assert_eq!(CHANNELS.len(), 17);
        assert_eq!(CHANNELS[4], ("ai", Kind::Unreliable, 0, 1.0));
        assert_eq!(CHANNELS[5].1, Kind::Buffered);
        assert_eq!(CHANNELS[9].1, Kind::Unordered);
        assert_eq!(CHANNELS[7].2, 1);
    }
}
