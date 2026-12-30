//! How deep in the main thread's stack the world is made, for
//! `--restart-check` ([`crate::restart_check`]). Invented: a check's.
//!
//! Windows gives the main thread 1 MB, and a start holds what every function
//! above it takes. How deep that is differs little from run to run, so it is
//! measured where the scene, the island and the game are made, by the
//! address of a local, and shows a way in that has grown long before the
//! stack is full. Nothing is measured on a thread that did not [`begin`].

use std::cell::Cell;

thread_local! {
    /// Where the thread's stack began, and the deepest [`here`] since
    /// [`take_deepest`].
    static BEGAN: Cell<Option<usize>> = const { Cell::new(None) };
    static DEEPEST: Cell<usize> = const { Cell::new(0) };
}

#[inline(never)]
fn address() -> usize {
    let here = 0u8;
    std::hint::black_box(&raw const here).addr()
}

/// This thread is measured from here on.
pub fn begin() {
    BEGAN.set(Some(address()));
}

/// Notes how deep the caller is.
pub fn here() {
    if let Some(began) = BEGAN.get() {
        DEEPEST.set(DEEPEST.get().max(began.abs_diff(address())));
    }
}

/// The deepest noted since this was last asked, bytes.
pub fn take_deepest() -> usize {
    DEEPEST.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[inline(never)]
    fn holding_more() {
        let room = [0u8; 50_000];
        std::hint::black_box(&room);
        here();
        std::hint::black_box(&room);
    }

    #[test]
    fn the_deepest_is_told_once() {
        here();
        assert_eq!(take_deepest(), 0, "not begun");
        begin();
        here();
        assert!(take_deepest() < 50_000);
        holding_more();
        here();
        assert!(take_deepest() >= 50_000);
        assert_eq!(take_deepest(), 0);
    }
}
