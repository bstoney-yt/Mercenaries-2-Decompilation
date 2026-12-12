//! The 360's bit stream: values packed least significant bit first into
//! 32-bit words, each word stored little-endian.
//!
//! From the 360 code:
//! - `BitStream_WriteBits` 0x8284B440 and `BitStream_ReadBits` 0x8284B578
//!   move up to 32 bits at a time. The writer ORs the value's low bits in
//!   above the bits already in the word. When the word reaches 32 bits, it
//!   is stored and the writer starts a fresh word.
//! - The word store (0x82850EE8) and load (0x82851310) go byte by byte,
//!   low byte first, so the bytes are little-endian although the console
//!   is big-endian.
//! - A reader starts with its word "used up" (32 bits), so its first read
//!   loads a word.
//! - Finishing a stream (0x8284AB38 calls 0x8284B258) stores the word in
//!   hand even when it holds no bits, so a stream always ends on a whole
//!   word.
//! - A load past the end clears the stream's "good" flag (+0x18) and
//!   leaves the old word in place. The next load after that gives zero
//!   (0x8284B368 tests the flag first).
//! - The wrappers (0x8284A748..0x8284AAF8): Bool is 1 bit. U8 and U16 read
//!   n bits and keep the low byte or half. U64 sends the low 32 bits
//!   first, then the remaining n - 32.
//! - Serializers run one body for three jobs, given `{mode, stream, bit
//!   count}`. Mode 2 writes and any other mode reads. The bit count always
//!   grows. With no stream, nothing moves and only the size is counted.
//!
//! Invented: on the 360 a stream spans a chain of packet buffers and
//! starts a new one when a buffer fills (0x82851F18). Here a stream is one
//! growable byte buffer. Chaining packets belongs to the transport (piece
//! 1).

/// `Int_BitsFor`: the bits needed to hold `max`. Every bit width a
/// channel uses comes from this, for example 4 for the count of up to 8
/// messages.
///
/// From the 360 code (the loop in 0x82477E00 and 0x8249B8C0): it counts
/// one bit per halving until the value is 0 or 1, never more than 32.
/// `bits_for(0)` and `bits_for(1)` are both 1.
pub const fn bits_for(max: u32) -> u32 {
    let mut v = max;
    let mut i = 0;
    while i < 32 {
        i += 1;
        if v & !1 == 0 {
            return i;
        }
        v >>= 1;
    }
    32
}

/// Writes bits into whole little-endian words.
#[derive(Clone, Debug, Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    /// The word being filled (+0x14).
    word: u32,
    /// Bits already in `word` (+0x10).
    used: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Writes the low `n` bits of `value` (n ≤ 32), as 0x8284B440 does.
    pub fn write_bits(&mut self, mut value: u32, mut n: u32) {
        debug_assert!(n <= 32);
        loop {
            let take = (32 - self.used).min(n);
            let part = if take == 32 {
                value
            } else {
                value & ((1u32 << take) - 1)
            };
            // `used` is 32 only right after a full word, which is flushed
            // at once, so the shift is always below 32 here.
            if take > 0 {
                self.word |= part << self.used;
            }
            self.used += take;
            if self.used == 32 {
                self.flush_word();
            }
            n -= take;
            if n == 0 {
                break;
            }
            value = if take == 32 { 0 } else { value >> take };
        }
    }

    fn flush_word(&mut self) {
        self.bytes.extend_from_slice(&self.word.to_le_bytes());
        self.word = 0;
        self.used = 0;
    }

    /// Bits written so far, the partial word included.
    pub fn bit_len(&self) -> usize {
        self.bytes.len() * 8 + self.used as usize
    }

    /// Stores the word in hand, even an empty one (0x8284AB38), and
    /// returns the bytes.
    pub fn finish(mut self) -> Vec<u8> {
        self.bytes.extend_from_slice(&self.word.to_le_bytes());
        self.bytes
    }
}

/// Reads bits back from little-endian words.
#[derive(Clone, Debug)]
pub struct BitReader<'a> {
    bytes: &'a [u8],
    pos: usize,
    word: u32,
    /// Bits of `word` already read; 32 forces a load.
    used: u32,
    good: bool,
}

impl<'a> BitReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            word: 0,
            used: 32,
            good: true,
        }
    }

    /// False once a read ran past the end (the 360's flag at +0x18).
    pub fn is_good(&self) -> bool {
        self.good
    }

    fn load_word(&mut self) {
        if !self.good {
            self.word = 0;
            return;
        }
        match self.bytes.get(self.pos..self.pos + 4) {
            Some(b) => {
                self.word = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                self.pos += 4;
            }
            // The first failed load keeps the old word (0x82851310 does
            // not write when it fails).
            None => self.good = false,
        }
    }

    /// Reads `n` bits (n ≤ 32), as 0x8284B578 does.
    pub fn read_bits(&mut self, mut n: u32) -> u32 {
        debug_assert!(n <= 32);
        let mut out = 0u32;
        let mut shift = 0u32;
        loop {
            if self.used == 32 {
                self.load_word();
                self.used = 0;
            }
            let take = (32 - self.used).min(n);
            let mask = if take == 32 {
                u32::MAX
            } else {
                (1u32 << take) - 1
            };
            let part = (self.word >> self.used) & mask;
            self.used += take;
            if take > 0 && shift < 32 {
                out |= part << shift;
            }
            n -= take;
            if n == 0 {
                break;
            }
            shift += take;
        }
        out
    }
}

/// Where a serializer's bits go.
#[derive(Debug)]
pub enum Io<'s, 'a> {
    /// Only count the bits (the 360's null stream).
    Size,
    Write(&'s mut BitWriter),
    Read(&'s mut BitReader<'a>),
}

/// The serializer context `{mode, stream, bit count}`: one body serves
/// sizing, writing and reading.
#[derive(Debug)]
pub struct Stream<'s, 'a> {
    io: Io<'s, 'a>,
    /// Bits this serializer has walked over, in every mode (word 2).
    pub bits: u32,
}

impl<'s, 'a> Stream<'s, 'a> {
    /// A sizing pass in write mode: counts bits, moves none.
    pub fn sizer() -> Self {
        Self {
            io: Io::Size,
            bits: 0,
        }
    }

    pub fn writer(w: &'s mut BitWriter) -> Self {
        Self {
            io: Io::Write(w),
            bits: 0,
        }
    }

    pub fn reader(r: &'s mut BitReader<'a>) -> Self {
        Self {
            io: Io::Read(r),
            bits: 0,
        }
    }

    /// Mode 2 on the 360. A sizing pass counts as writing: the values in
    /// hand are what gets measured.
    pub fn is_writing(&self) -> bool {
        !matches!(self.io, Io::Read(_))
    }

    /// The core step: `n` bits of `*v`, written or read.
    pub fn bits(&mut self, v: &mut u32, n: u32) {
        self.bits += n;
        match &mut self.io {
            Io::Size => {}
            Io::Write(w) => w.write_bits(*v, n),
            Io::Read(r) => *v = r.read_bits(n),
        }
    }

    /// One bit; reads give true for any nonzero bit.
    pub fn bool(&mut self, v: &mut bool) {
        let mut x = u32::from(*v);
        self.bits(&mut x, 1);
        *v = x != 0;
    }

    pub fn u8(&mut self, v: &mut u8, n: u32) {
        let mut x = u32::from(*v);
        self.bits(&mut x, n);
        *v = x as u8;
    }

    pub fn u16(&mut self, v: &mut u16, n: u32) {
        let mut x = u32::from(*v);
        self.bits(&mut x, n);
        *v = x as u16;
    }

    pub fn u32(&mut self, v: &mut u32, n: u32) {
        self.bits(v, n);
    }

    /// The low 32 bits first, then the remaining `n - 32` (0x8284AA68 and
    /// 0x8284A860).
    pub fn u64(&mut self, v: &mut u64, n: u32) {
        let mut lo = *v as u32;
        if n <= 32 {
            self.bits(&mut lo, n);
            *v = u64::from(lo);
        } else {
            let mut hi = (*v >> 32) as u32;
            self.bits(&mut lo, 32);
            self.bits(&mut hi, n - 32);
            *v = u64::from(lo) | (u64::from(hi) << 32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_for_counts_halvings() {
        assert_eq!(bits_for(0), 1);
        assert_eq!(bits_for(1), 1);
        assert_eq!(bits_for(2), 2);
        assert_eq!(bits_for(3), 2);
        assert_eq!(bits_for(6), 3);
        assert_eq!(bits_for(8), 4);
        assert_eq!(bits_for(255), 8);
        assert_eq!(bits_for(u32::MAX), 32);
    }

    #[test]
    fn bits_fill_a_word_low_bit_first_and_store_it_little_endian() {
        let mut w = BitWriter::new();
        w.write_bits(0b1, 1);
        w.write_bits(0b10, 2);
        w.write_bits(0xAB, 8);
        // word = 1 | 0b10 << 1 | 0xAB << 3 = 0x55D
        assert_eq!(w.finish(), vec![0x5D, 0x05, 0, 0]);
    }

    #[test]
    fn a_value_split_across_words_carries_its_high_bits_over() {
        let mut w = BitWriter::new();
        w.write_bits(0x7FFF_FFFF, 31);
        w.write_bits(0b101, 3);
        // First word: 31 ones then the 1 from 0b101; second word: 0b10.
        assert_eq!(w.finish(), vec![0xFF, 0xFF, 0xFF, 0xFF, 0x02, 0, 0, 0]);
    }

    #[test]
    fn finishing_stores_the_word_in_hand_even_when_empty() {
        let mut w = BitWriter::new();
        w.write_bits(0xDEAD_BEEF, 32);
        assert_eq!(w.finish(), vec![0xEF, 0xBE, 0xAD, 0xDE, 0, 0, 0, 0]);
        assert_eq!(BitWriter::new().finish(), vec![0, 0, 0, 0]);
    }

    #[test]
    fn reads_give_back_what_was_written() {
        let mut w = BitWriter::new();
        let vals = [
            (1u32, 1u32),
            (5, 3),
            (0xFFFF, 16),
            (0x1234_5678, 32),
            (0, 7),
            (99, 13),
        ];
        for &(v, n) in &vals {
            w.write_bits(v, n);
        }
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        for &(v, n) in &vals {
            assert_eq!(r.read_bits(n), v);
        }
        assert!(r.is_good());
    }

    #[test]
    fn reading_past_the_end_keeps_the_old_word_once_then_gives_zero() {
        let bytes = [0x0F, 0, 0, 0];
        let mut r = BitReader::new(&bytes);
        assert_eq!(r.read_bits(32), 0x0F);
        // The failed load keeps 0x0F in hand.
        assert_eq!(r.read_bits(8), 0x0F);
        assert!(!r.is_good());
        // The used-up word has 24 bits left; the next load gives zero.
        assert_eq!(r.read_bits(24), 0);
        assert_eq!(r.read_bits(8), 0);
    }

    #[test]
    fn one_body_sizes_writes_and_reads() {
        fn body(s: &mut Stream, flag: &mut bool, a: &mut u8, b: &mut u16, c: &mut u64) {
            s.bool(flag);
            s.u8(a, 5);
            s.u16(b, 16);
            s.u64(c, 40);
        }
        let (mut f, mut a, mut b, mut c) = (true, 21u8, 0xBEEFu16, 0x12_3456_789Au64);

        let mut sz = Stream::sizer();
        body(&mut sz, &mut f, &mut a, &mut b, &mut c);
        assert_eq!(sz.bits, 1 + 5 + 16 + 40);

        let mut w = BitWriter::new();
        let mut ws = Stream::writer(&mut w);
        body(&mut ws, &mut f, &mut a, &mut b, &mut c);
        assert_eq!(ws.bits, 62);
        let bytes = w.finish();
        assert_eq!(bytes.len(), 8);

        let (mut f2, mut a2, mut b2, mut c2) = (false, 0u8, 0u16, 0u64);
        let mut r = BitReader::new(&bytes);
        let mut rs = Stream::reader(&mut r);
        body(&mut rs, &mut f2, &mut a2, &mut b2, &mut c2);
        assert_eq!((f2, a2, b2, c2), (f, a, b, c));
        assert_eq!(rs.bits, 62);
    }

    #[test]
    fn u8_keeps_only_the_low_byte_of_what_it_reads() {
        let mut w = BitWriter::new();
        w.write_bits(0x1FF, 9);
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        let mut s = Stream::reader(&mut r);
        let mut v = 0u8;
        s.u8(&mut v, 9);
        assert_eq!(v, 0xFF);
    }

    #[test]
    fn u64_at_or_under_32_bits_is_one_read() {
        let mut w = BitWriter::new();
        let mut s = Stream::writer(&mut w);
        let mut v = 0xFFFF_FFFF_0000_0ABCu64;
        s.u64(&mut v, 12);
        assert_eq!(v, 0xABC);
        assert_eq!(w.finish(), vec![0xBC, 0x0A, 0, 0]);
    }
}
