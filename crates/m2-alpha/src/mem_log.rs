//! What the game's memory is, logged every minute (`memory:` lines), so a
//! long run shows what holds it and what grows (three games of a playtest
//! night held over 5 GB each, 2026-12-27). A tool of the port's own; the
//! original has none known.
//!
//! Three figures are set against each other: what the system says the
//! process has, what of the heap is in use ([`Counted`]), and what each
//! owner says it holds ([`m2_engine::memory`]). Heap no owner claims is
//! something the lines don't name yet; a process far larger than its heap
//! is memory the allocator keeps after it was freed, or the drivers'.

#![cfg_attr(target_os = "android", allow(dead_code))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use m2_engine::memory::{self, Held, Readers};
use m2_sys::memory::ProcessMemory;

/// How often the lines are logged, wall clock.
const LOG_EVERY: Duration = Duration::from_secs(60);
/// How often owners the logging thread can't reach say what they hold.
pub const SAY_EVERY: Duration = Duration::from_secs(20);

/// The heap in use, counted by the size of its blocks: up to each of
/// these bytes, and larger.
const CLASSES: [usize; 5] = [256, 4 << 10, 64 << 10, 1 << 20, 16 << 20];
const CLASS_NAMES: [&str; CLASSES.len() + 1] =
    ["256 B", "4 KB", "64 KB", "1 MB", "16 MB", "larger"];
/// The counts are split so that threads seldom write the same ones.
const SHARDS: usize = 32;

/// Bytes and blocks, by size class. A block may be freed by another thread
/// than took it, so only the sums over all shards mean something.
#[repr(align(128))]
struct Shard {
    bytes: [AtomicI64; CLASS_NAMES.len()],
    blocks: [AtomicI64; CLASS_NAMES.len()],
}

/// The system's allocator, counting what is in use.
pub struct Counted {
    shards: [Shard; SHARDS],
}

thread_local! {
    /// The shard this thread counts in. (No destructor and nothing to
    /// allocate, so the allocator may use it.)
    static SHARD: Cell<usize> = const { Cell::new(usize::MAX) };
    /// The bytes this thread has taken less those it gave back.
    static NET: Cell<i64> = const { Cell::new(0) };
}
static NEXT_SHARD: AtomicUsize = AtomicUsize::new(0);

fn class_of(size: usize) -> usize {
    CLASSES
        .iter()
        .position(|&most| size <= most)
        .unwrap_or(CLASSES.len())
}

impl Counted {
    pub const fn new() -> Self {
        Self {
            shards: [const {
                Shard {
                    bytes: [const { AtomicI64::new(0) }; CLASS_NAMES.len()],
                    blocks: [const { AtomicI64::new(0) }; CLASS_NAMES.len()],
                }
            }; SHARDS],
        }
    }

    fn count(&self, size: usize, blocks: i64) {
        let shard = SHARD
            .try_with(|s| {
                if s.get() == usize::MAX {
                    s.set(NEXT_SHARD.fetch_add(1, Relaxed) % SHARDS);
                }
                s.get()
            })
            .unwrap_or(0);
        let (s, class) = (&self.shards[shard], class_of(size));
        let bytes = size as i64 * blocks;
        let _ = NET.try_with(|n| n.set(n.get() + bytes));
        s.bytes[class].fetch_add(bytes, Relaxed);
        s.blocks[class].fetch_add(blocks, Relaxed);
    }

    /// What is in use now, by size class.
    fn in_use(&self) -> [(u64, u64); CLASS_NAMES.len()] {
        let sum =
            |of: &dyn Fn(&Shard) -> i64| self.shards.iter().map(of).sum::<i64>().max(0) as u64;
        std::array::from_fn(|c| {
            (
                sum(&|s| s.bytes[c].load(Relaxed)),
                sum(&|s| s.blocks[c].load(Relaxed)),
            )
        })
    }
}

// SAFETY: every call is passed on unchanged to the system's allocator,
// which keeps the trait's promises; counting neither allocates nor panics.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller keeps `alloc`'s conditions.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            self.count(layout.size(), 1);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller keeps `alloc_zeroed`'s conditions.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            self.count(layout.size(), 1);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        // SAFETY: `p` came from `System` by this allocator, with `layout`.
        unsafe { System.dealloc(p, layout) };
        self.count(layout.size(), -1);
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: `p` came from `System` by this allocator, with `layout`;
        // the caller keeps the conditions on `size`.
        let new = unsafe { System.realloc(p, layout, size) };
        if !new.is_null() {
            self.count(layout.size(), -1);
            self.count(size, 1);
        }
        new
    }
}

/// Counts the game's heap. Android has an allocator of its own
/// (`android.rs`), uncounted.
#[cfg(not(target_os = "android"))]
#[global_allocator]
static HEAP: Counted = Counted::new();

/// The heap in use by size class, where it is counted.
fn heap() -> Option<[(u64, u64); CLASS_NAMES.len()]> {
    #[cfg(not(target_os = "android"))]
    return Some(HEAP.in_use());
    #[cfg(target_os = "android")]
    None
}

/// Lets what is built on one thread be measured
/// ([`m2_engine::memory::Building`]).
pub fn start() {
    memory::count_threads_with(|| NET.try_with(Cell::get).unwrap_or(0));
}

/// Something done at most every so often.
#[derive(Debug)]
pub struct Every {
    last: Mutex<Option<Instant>>,
    wait: Duration,
}

impl Every {
    pub const fn new(wait: Duration) -> Self {
        Self {
            last: Mutex::new(None),
            wait,
        }
    }

    /// Whether it is time again (the first time asked, it is).
    pub fn due(&self) -> bool {
        self.due_at(Instant::now())
    }

    fn due_at(&self, now: Instant) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| now.duration_since(t) < self.wait) {
            return false;
        }
        *last = Some(now);
        true
    }
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// The lines for `owners` (on the heap) and `outside` (what is not, or
/// not known to be).
fn lines(
    process: Option<ProcessMemory>,
    heap: Option<[(u64, u64); CLASS_NAMES.len()]>,
    readers: &Readers,
    owners: &[(&str, Vec<Held>)],
    outside: &[Held],
) -> Vec<String> {
    let live: u64 = heap.iter().flatten().map(|c| c.0).sum();
    let list = |held: &[Held]| {
        held.iter()
            .map(|h| format!("{} {:.1} MB in {}", h.name, mb(h.bytes), h.count))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = Vec::new();
    let of_process = process.map_or("not known".to_owned(), |p| {
        let more = |name: &str, b: Option<u64>| {
            b.map_or(String::new(), |b| format!(", {name} {:.0} MB", mb(b)))
        };
        format!(
            "{:.0} MB resident{}{}{}",
            mb(p.resident),
            more("peak", p.peak),
            more("private", p.private),
            more("swapped", p.swapped)
        )
    });
    let of_heap = heap.map_or("not counted".to_owned(), |h| {
        let classes: Vec<String> = (CLASS_NAMES.iter().zip(h))
            .map(|(name, (bytes, blocks))| format!("{name} {:.0} MB in {blocks}", mb(bytes)))
            .collect();
        format!(
            "{:.0} MB in use in {} blocks (by size up to: {})",
            mb(live),
            h.iter().map(|c| c.1).sum::<u64>(),
            classes.join(", ")
        )
    });
    out.push(format!("memory: process {of_process}; heap {of_heap}"));

    let mut claimed = 0;
    let caches: Vec<Held> = (readers.caches.iter())
        .chain(&readers.indexes)
        .cloned()
        .collect();
    let caches = [("archive readers", caches)];
    for (owner, held) in caches.iter().chain(owners) {
        let bytes: u64 = held.iter().map(|h| h.bytes).sum();
        claimed += bytes;
        out.push(format!(
            "memory of {owner}: {:.1} MB: {}",
            mb(bytes),
            list(held)
        ));
    }
    out.push(format!(
        "memory of archive readers at most since the last line: {:.1} MB; {} opened since the start",
        mb(readers.peak),
        readers.opened
    ));
    if !outside.is_empty() {
        out.push(format!("memory not counted as heap: {}", list(outside)));
    }
    if heap.is_some() {
        let kept = process.map_or(String::new(), |p| {
            format!(
                "; process less heap in use: {:.0} MB",
                mb(p.resident) - mb(live)
            )
        });
        out.push(format!(
            "memory claimed by owners: {:.0} MB; heap in use no owner claims: {:.0} MB{kept}",
            mb(claimed),
            mb(live) - mb(claimed)
        ));
    }
    out
}

/// Logs the memory lines if a minute has gone. `owners` is asked only
/// then: what the logging thread can count itself, then what is not known
/// to be on the heap.
pub fn log(owners: impl FnOnce() -> (Vec<(&'static str, Vec<Held>)>, Vec<Held>)) {
    static LOGGED: Every = Every::new(LOG_EVERY);
    if !LOGGED.due() {
        return;
    }
    let (mut owners, outside) = owners();
    owners.extend(memory::published());
    let readers = memory::readers();
    for line in lines(
        m2_sys::memory::process_memory(),
        heap(),
        &readers,
        &owners,
        &outside,
    ) {
        eprintln!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heap_counts_what_is_in_use_by_size() {
        let a = Counted::new();
        let small = Layout::from_size_align(100, 8).unwrap();
        let big = Layout::from_size_align(5000, 8).unwrap();
        // SAFETY: neither layout is of no bytes, and each block is given
        // back once, with the layout it has.
        unsafe {
            let p = a.alloc(small);
            let q = a.alloc_zeroed(big);
            assert_eq!(a.in_use()[0], (100, 1));
            assert_eq!(a.in_use()[2], (5000, 1));
            // Grown, it counts at its new size.
            let p = a.realloc(p, small, 300);
            assert_eq!((a.in_use()[0], a.in_use()[1]), ((0, 0), (300, 1)));
            a.dealloc(p, Layout::from_size_align(300, 8).unwrap());
            // Freed on another thread it still comes off.
            let (at, a) = (q as usize, &a);
            std::thread::scope(|s| {
                s.spawn(move || a.dealloc(at as *mut u8, big));
            });
        }
        assert_eq!(a.in_use(), [(0, 0); CLASS_NAMES.len()]);
    }

    #[test]
    fn the_games_heap_is_counted() {
        // At least this one, whatever the other tests hold meanwhile.
        let v = vec![0u8; 64 << 20];
        let (bytes, blocks) = heap().unwrap()[5];
        assert!(bytes >= 64 << 20 && blocks >= 1, "{bytes} in {blocks}");
        assert_eq!(std::hint::black_box(&v).len(), 64 << 20);
    }

    #[test]
    fn what_is_built_on_a_thread_is_measured() {
        start();
        let building = memory::Building::start();
        let kept: Vec<Vec<u8>> = (0..10).map(|_| vec![1u8; 10_000]).collect();
        drop(vec![0u8; 1 << 20]);
        let other = std::thread::spawn(|| vec![1u8; 1 << 20]).join().unwrap();
        let bytes = building.kept();
        assert!((100_000..200_000).contains(&bytes), "{bytes}");
        assert_eq!((kept.len(), other.len()), (10, 1 << 20));
    }

    #[test]
    fn it_is_due_at_first_and_then_after_the_wait() {
        let every = Every::new(Duration::from_secs(60));
        let t = Instant::now();
        assert!(every.due_at(t));
        assert!(!every.due_at(t + Duration::from_secs(59)));
        assert!(every.due_at(t + Duration::from_secs(60)));
        assert!(!every.due_at(t + Duration::from_secs(61)));
    }

    #[test]
    fn the_lines_say_what_no_owner_claims() {
        const MB: u64 = 1 << 20;
        let mut heap = [(0, 0); CLASS_NAMES.len()];
        heap[3] = (300 * MB, 400);
        heap[5] = (100 * MB, 2);
        let process = ProcessMemory {
            resident: 1000 * MB,
            peak: Some(1200 * MB),
            private: None,
            swapped: None,
        };
        let readers = Readers {
            caches: vec![Held::new("asset loader", 30, 90 * MB)],
            indexes: Some(Held::new("archive indexes", 1, 10 * MB)),
            peak: 256 * MB,
            opened: 7,
        };
        let owners = [("sound", vec![Held::new("keys", 5, 50 * MB)])];
        let outside = [Held::new("gpu pages", 3, 48 * MB)];
        let lines = lines(Some(process), Some(heap), &readers, &owners, &outside);
        assert_eq!(
            lines[0],
            "memory: process 1000 MB resident, peak 1200 MB; heap 400 MB in use in 402 blocks \
             (by size up to: 256 B 0 MB in 0, 4 KB 0 MB in 0, 64 KB 0 MB in 0, 1 MB 300 MB in 400, \
             16 MB 0 MB in 0, larger 100 MB in 2)"
        );
        assert_eq!(
            lines[1..],
            [
                "memory of archive readers: 100.0 MB: asset loader 90.0 MB in 30, \
                 archive indexes 10.0 MB in 1",
                "memory of sound: 50.0 MB: keys 50.0 MB in 5",
                "memory of archive readers at most since the last line: 256.0 MB; \
                 7 opened since the start",
                "memory not counted as heap: gpu pages 48.0 MB in 3",
                "memory claimed by owners: 150 MB; heap in use no owner claims: 250 MB; \
                 process less heap in use: 600 MB",
            ]
        );
    }
}
