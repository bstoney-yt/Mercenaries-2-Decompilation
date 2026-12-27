//! What holds memory, for the log: a tool of the port's own, nothing of
//! the original's.
//!
//! Owners count what they hold as [`Held`] lines. What several owners
//! share is counted once, for the first asked ([`Seen`]). The archives'
//! caches of decoded blocks ([`crate::AssetSource`]), which live on many
//! threads, keep a [`Meter`] each; what other threads or parts of the game
//! hold they [`publish`].

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use rapier3d::prelude as r;

use crate::assets::DecodedTexture;
use crate::audio::SoundBuffer;

/// So many things of one owner, and the bytes they take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub name: String,
    pub count: usize,
    pub bytes: u64,
}

impl Held {
    pub fn new(name: impl Into<String>, count: usize, bytes: u64) -> Self {
        Self {
            name: name.into(),
            count,
            bytes,
        }
    }
}

/// What has been counted, by address.
#[derive(Debug, Default)]
pub struct Seen(HashSet<usize>);

impl Seen {
    /// Whether what `of` points at is met for the first time. (Addresses
    /// tell things apart only while all that was met is still held.)
    pub fn first<T: ?Sized>(&mut self, of: &Arc<T>) -> bool {
        self.0.insert(Arc::as_ptr(of).cast::<()>() as usize)
    }

    /// The bytes of a collision shape not met before (0 for one that was).
    pub fn shape(&mut self, shape: &r::SharedShape) -> u64 {
        if !self.first(&shape.0) {
            return 0;
        }
        if let Some(mesh) = shape.as_trimesh() {
            return mesh.total_memory_size() as u64;
        }
        if let Some(c) = shape.as_compound() {
            return c.shapes().iter().map(|(_, s)| self.shape(s) + 64).sum();
        }
        // A box, a ball, a hull: small, taken as its points' worth.
        let points = shape.as_convex_polyhedron().map_or(0, |c| c.points().len());
        64 + points as u64 * 64
    }

    /// The bytes of a decoded sound's samples not met before.
    pub fn sound(&mut self, sound: &SoundBuffer) -> u64 {
        if self.first(&sound.samples) {
            size_of_val(&*sound.samples) as u64
        } else {
            0
        }
    }

    /// `sounds` as one line, each counted once.
    pub fn sounds<'a>(
        &mut self,
        name: &str,
        sounds: impl IntoIterator<Item = &'a SoundBuffer>,
    ) -> Held {
        let mut held = Held::new(name, 0, 0);
        for s in sounds {
            let bytes = self.sound(s);
            held.count += usize::from(bytes > 0);
            held.bytes += bytes;
        }
        held
    }
}

impl DecodedTexture {
    /// The bytes of its mips.
    pub fn bytes(&self) -> u64 {
        self.mips.iter().map(|m| m.capacity() as u64).sum()
    }
}

/// What one archive reader's cache of decoded blocks holds, kept up by the
/// reader as it reads.
#[derive(Debug)]
pub(crate) struct Meter {
    name: Mutex<String>,
    blocks: AtomicUsize,
    bytes: AtomicU64,
    /// The archive's own index, which every reader has a copy of.
    index: u64,
}

static METERS: Mutex<Vec<Weak<Meter>>> = Mutex::new(Vec::new());
/// All caches' and indexes' bytes, and the most they were since last asked.
static CACHED: AtomicU64 = AtomicU64::new(0);
static CACHED_PEAK: AtomicU64 = AtomicU64::new(0);
static OPENED: AtomicUsize = AtomicUsize::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn cached_more(bytes: u64) {
    let now = CACHED.fetch_add(bytes, Relaxed) + bytes;
    CACHED_PEAK.fetch_max(now, Relaxed);
}

impl Meter {
    /// A reader's, named after the thread opening it until
    /// [`rename`](Self::rename)d.
    pub(crate) fn new(index: u64) -> Arc<Self> {
        let thread = std::thread::current();
        let meter = Arc::new(Self {
            name: Mutex::new(thread.name().unwrap_or("short-lived").to_owned()),
            blocks: AtomicUsize::new(0),
            bytes: AtomicU64::new(0),
            index,
        });
        let mut all = lock(&METERS);
        all.retain(|m| m.strong_count() > 0);
        all.push(Arc::downgrade(&meter));
        OPENED.fetch_add(1, Relaxed);
        cached_more(index);
        meter
    }

    pub(crate) fn rename(&self, name: &str) {
        name.clone_into(&mut lock(&self.name));
    }

    /// The cache holds `blocks` blocks of `bytes` now.
    pub(crate) fn set(&self, blocks: usize, bytes: usize) {
        self.blocks.store(blocks, Relaxed);
        let bytes = bytes as u64;
        let was = self.bytes.swap(bytes, Relaxed);
        if bytes >= was {
            cached_more(bytes - was);
        } else {
            CACHED.fetch_sub(was - bytes, Relaxed);
        }
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        CACHED.fetch_sub(*self.bytes.get_mut() + self.index, Relaxed);
    }
}

/// The archive readers open now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readers {
    /// By name: the decoded blocks they cache.
    pub caches: Vec<Held>,
    /// The readers, and their copies of the archives' indexes.
    pub indexes: Option<Held>,
    /// The most caches and indexes held at once since last asked, bytes.
    pub peak: u64,
    /// Readers opened since the start.
    pub opened: usize,
}

/// What the archive readers hold now.
pub fn readers() -> Readers {
    let all: Vec<Arc<Meter>> = lock(&METERS).iter().filter_map(Weak::upgrade).collect();
    let mut by_name: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut index = 0;
    for m in &all {
        let of = by_name.entry(lock(&m.name).clone()).or_default();
        of.0 += m.blocks.load(Relaxed);
        of.1 += m.bytes.load(Relaxed);
        index += m.index;
    }
    let peak = CACHED_PEAK.swap(CACHED.load(Relaxed), Relaxed);
    Readers {
        caches: by_name
            .into_iter()
            .map(|(name, (blocks, bytes))| Held::new(name, blocks, bytes))
            .collect(),
        indexes: Some(Held::new("archive indexes", all.len(), index)),
        peak,
        opened: OPENED.load(Relaxed),
    }
}

static PUBLISHED: Mutex<BTreeMap<&'static str, Vec<Held>>> = Mutex::new(BTreeMap::new());

/// Says what `owner` holds now, in place of what it said last: for what
/// the log's own thread can't reach.
pub fn publish(owner: &'static str, held: Vec<Held>) {
    lock(&PUBLISHED).insert(owner, held);
}

/// What each owner last said it holds.
pub fn published() -> Vec<(&'static str, Vec<Held>)> {
    lock(&PUBLISHED)
        .iter()
        .map(|(o, h)| (*o, h.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(samples: usize) -> SoundBuffer {
        SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 48_000,
            samples: vec![0i16; samples].into(),
        }
    }

    #[test]
    fn what_is_shared_is_counted_once() {
        let mut seen = Seen::default();
        let (a, b) = (sound(100), sound(50));
        let copy = a.clone();
        assert_eq!(
            seen.sounds("cues", [&a, &copy, &b]),
            Held::new("cues", 2, 300)
        );
        // Another owner of the same sound adds nothing.
        assert_eq!(seen.sounds("playing", [&copy]), Held::new("playing", 0, 0));

        let mesh = r::SharedShape::trimesh(
            vec![r::Vector::ZERO, r::Vector::X, r::Vector::Y],
            vec![[0, 1, 2]],
        )
        .unwrap();
        assert!(seen.shape(&mesh) > 48);
        assert_eq!(seen.shape(&mesh.clone()), 0);
    }

    #[test]
    fn a_readers_cache_is_counted_while_it_is_open() {
        let of = |name: &str| readers().caches.into_iter().find(|h| h.name == name);
        let meter = Meter::new(10);
        meter.rename("meter test");
        meter.set(3, 5 << 20);
        assert_eq!(of("meter test"), Some(Held::new("meter test", 3, 5 << 20)));
        meter.set(1, 1 << 20);
        assert_eq!(of("meter test"), Some(Held::new("meter test", 1, 1 << 20)));
        drop(meter);
        assert_eq!(of("meter test"), None);
    }

    #[test]
    fn an_owner_replaces_what_it_said() {
        publish("publish test", vec![Held::new("a", 1, 2)]);
        publish("publish test", vec![Held::new("a", 2, 4)]);
        let said = published();
        let ours: Vec<_> = said.iter().filter(|p| p.0 == "publish test").collect();
        assert_eq!(ours, [&("publish test", vec![Held::new("a", 2, 4)])]);
    }
}
