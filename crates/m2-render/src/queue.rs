//! The sort-key draw queue.
//!
//! Mirrors the three steps the engine's `PgPrimitive` class is named with
//! (`AssignKeys`, `Sort`, `SubmitToGPU`, from the executable's readable
//! strings only): primitives are collected during the frame, given sort keys
//! once the camera is known, sorted, and submitted to a backend in key order.
//! The implementation is a clean-room design.

use m2_math::glam::{Mat4, Vec3};

use crate::backend::{BackendError, DrawCall, RenderBackend, View};
use crate::key::{KeyFields, Layer, MaterialId, SortKey};

/// A draw call plus what it needs to be ordered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Primitive {
    pub call: DrawCall,
    pub layer: Layer,
    pub translucent: bool,
    /// World-space point the depth sort measures, usually the bounds centre.
    pub sort_origin: Vec3,
    /// Final tiebreak; only the low 15 bits are kept.
    pub user: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Collecting,
    Keyed,
    Sorted,
}

/// Errors from driving the queue out of order or from the backend.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum QueueError {
    #[error("sort called before assign_keys")]
    NotKeyed,
    #[error("submit called before sort")]
    NotSorted,
    #[error(transparent)]
    Backend(#[from] BackendError),
}

/// What a submit sent to the backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubmitStats {
    pub draws: usize,
    /// Times consecutive draws used different materials (the first draw
    /// counts as one).
    pub material_changes: usize,
}

/// Where each thing was when it was last drawn, to tell what changed place
/// since the last frame ([`DrawQueue::place`]). The 360 stamps a placement
/// each time it is set and compares the stamps (0x821BFF70); this compares
/// the placements themselves, so one set again to the same place counts
/// as still. A frame that draws the last one's step over again (`repeated`
/// to [`DrawQueue::with_places`]) says of each thing what that one said.
#[derive(Debug, Default)]
pub struct Places {
    frame: u64,
    repeated: bool,
    /// Each thing's place, the frame it was given in and whether it had
    /// moved.
    last: crate::fasthash::FastMap<(&'static str, u64), (u64, u64, bool)>,
}

impl Places {
    /// Opens a frame, forgetting what was not drawn in the last one; a
    /// `repeated` one carries the last frame on.
    fn next_frame(&mut self, repeated: bool) {
        self.repeated = repeated;
        if repeated {
            return;
        }
        let frame = self.frame;
        self.last.retain(|_, p| p.1 == frame);
        self.frame += 1;
    }

    fn changed(&mut self, what: (&'static str, u64), at: &[Mat4]) -> bool {
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for v in at.iter().flat_map(|m| m.to_cols_array()) {
            h.write_u32(v.to_bits());
        }
        let now = h.finish();
        let moved = match self.last.get(&what) {
            Some(&(was, _, moved)) if was == now => self.repeated && moved,
            _ => true,
        };
        self.last.insert(what, (now, self.frame, moved));
        moved
    }
}

/// Collects one frame's primitives and submits them in sort order.
type Lists = (Vec<(SortKey, Primitive)>, Vec<(SortKey, u32)>);

thread_local! {
    /// The lists of the last [`DrawQueue`] dropped on this thread.
    static SPARE: std::cell::Cell<Option<Lists>> = const { std::cell::Cell::new(None) };
}

#[derive(Debug, Default)]
pub struct DrawQueue {
    entries: Vec<(SortKey, Primitive)>,
    /// Once sorted: each entry's key and place in `entries`, in draw
    /// order. The entries stay where they were pushed: moving a few
    /// thousand draw calls of some 200 bytes about in a stable sort cost
    /// more than sorting these pairs.
    order: Vec<(SortKey, u32)>,
    stage: Stage,
    /// Given to the draws pushed ([`DrawQueue::moved`]).
    moved: bool,
    /// Given by [`DrawQueue::one_model`].
    model_at: Option<Vec3>,
    places: Places,
}

impl Drop for DrawQueue {
    fn drop(&mut self) {
        let lists = (
            std::mem::take(&mut self.entries),
            std::mem::take(&mut self.order),
        );
        SPARE.set(Some(lists));
    }
}

impl DrawQueue {
    /// An empty queue, with the lists of the last queue dropped on this
    /// thread if any: a frame's queue grows to megabytes, and growing it
    /// from nothing each frame copies and maps it afresh.
    pub fn new() -> Self {
        let (mut entries, mut order) = SPARE.take().unwrap_or_default();
        entries.clear();
        order.clear();
        Self {
            entries,
            order,
            stage: Stage::Collecting,
            moved: false,
            model_at: None,
            places: Places::default(),
        }
    }

    /// The solid pieces pushed from here on are one model's, standing `at`:
    /// part faded away they sort together, from there, as the 360 gives a
    /// model's segments one depth (0x821C4498). `None`: each by itself.
    pub fn one_model(&mut self, at: Option<Vec3>) {
        self.model_at = at;
    }

    /// Where [`one_model`](Self::one_model) said.
    pub fn model_at(&self) -> Option<Vec3> {
        self.model_at
    }

    /// Takes the last frame's places for this one ([`place`](Self::place));
    /// [`take_places`](Self::take_places) gives them back for the next.
    /// `repeated`: nothing was stepped since that frame, so this one draws
    /// it over again.
    pub fn with_places(&mut self, mut places: Places, repeated: bool) {
        places.next_frame(repeated);
        self.places = places;
    }

    pub fn take_places(&mut self) -> Places {
        std::mem::take(&mut self.places)
    }

    /// What is pushed from here on is thing `id` of `kind`, standing `at`:
    /// marks it as moved if it was elsewhere, or not drawn, last frame.
    pub fn place(&mut self, kind: &'static str, id: u64, at: &[Mat4]) {
        self.moved = self.places.changed((kind, id), at);
    }

    /// Whether what is pushed from here on changed place since the last
    /// frame ([`DrawCall::moved`]).
    pub fn moved(&mut self, moved: bool) {
        self.moved = moved;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Adds a primitive. Any keys already assigned are invalidated, so
    /// [`assign_keys`](Self::assign_keys) must run again before submitting.
    pub fn push(&mut self, mut primitive: Primitive) {
        primitive.call.moved |= self.moved;
        self.entries.push((SortKey::default(), primitive));
        self.stage = Stage::Collecting;
    }

    /// Computes every primitive's key for `view`.
    pub fn assign_keys(&mut self, view: &View) {
        for (key, p) in &mut self.entries {
            *key = SortKey::new(KeyFields {
                layer: p.layer,
                translucent: p.translucent,
                material: p.call.material,
                depth: view.normalized_depth(p.sort_origin),
                user: p.user,
            });
        }
        self.stage = Stage::Keyed;
    }

    /// Orders primitives by key. Equal keys keep their push order.
    pub fn sort(&mut self) -> Result<(), QueueError> {
        if self.stage == Stage::Collecting {
            return Err(QueueError::NotKeyed);
        }
        self.order.clear();
        self.order.extend(
            self.entries
                .iter()
                .enumerate()
                .map(|(i, &(key, _))| (key, i as u32)),
        );
        // Unstable is safe: no two pairs are equal, and an equal key's
        // place breaks the tie, so equal keys keep their push order.
        self.order.sort_unstable();
        self.stage = Stage::Sorted;
        Ok(())
    }

    /// Keys in their current order.
    pub fn keys(&self) -> Box<dyn Iterator<Item = SortKey> + '_> {
        if self.stage == Stage::Sorted {
            Box::new(self.order.iter().map(|&(key, _)| key))
        } else {
            Box::new(self.entries.iter().map(|&(key, _)| key))
        }
    }

    /// Sends every primitive to `backend` in order and empties the queue,
    /// keeping its allocation. The backend must be inside a frame.
    ///
    /// On a backend error the queue is still emptied; the frame is lost
    /// either way and the primitives are rebuilt next frame.
    pub fn submit(&mut self, backend: &mut dyn RenderBackend) -> Result<SubmitStats, QueueError> {
        if self.stage != Stage::Sorted {
            return Err(QueueError::NotSorted);
        }
        let mut stats = SubmitStats::default();
        let mut last_material: Option<MaterialId> = None;
        let mut last_at: Option<Vec3> = None;
        let entries = &self.entries;
        let result = self.order.iter().try_for_each(|&(_, i)| {
            let p = &entries[i as usize].1;
            if p.translucent && last_at != Some(p.sort_origin) {
                backend.next_model();
                last_at = Some(p.sort_origin);
            }
            backend.draw(&p.call)?;
            stats.draws += 1;
            if last_material != Some(p.call.material) {
                stats.material_changes += 1;
                last_material = Some(p.call.material);
            }
            Ok(())
        });
        self.entries.clear();
        self.order.clear();
        self.stage = Stage::Collecting;
        result.map(|()| stats)
    }

    /// Runs [`assign_keys`](Self::assign_keys), [`sort`](Self::sort) and
    /// [`submit`](Self::submit) in one go.
    pub fn flush(
        &mut self,
        view: &View,
        backend: &mut dyn RenderBackend,
    ) -> Result<SubmitStats, QueueError> {
        self.assign_keys(view);
        self.sort()?;
        self.submit(backend)
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;

    /// From one frame to the next, what stayed where it was is still and
    /// what went elsewhere, or is new, has moved.
    #[test]
    fn what_changed_place_is_marked_as_moved() {
        let here = Mat4::IDENTITY;
        let there = Mat4::from_translation(Vec3::X);
        let mut places = Places::default();
        let mut seen = Vec::new();
        for (car, crate_) in [(here, here), (there, here), (there, here)] {
            let mut q = DrawQueue::new();
            q.with_places(places, false);
            q.place("car", 1, &[car]);
            let a = q.moved;
            q.place("crate", 1, &[crate_]);
            seen.push((a, q.moved));
            places = q.take_places();
        }
        assert_eq!(seen, [(true, true), (true, false), (false, false)]);
    }

    /// The window draws more often than it steps: a frame with no step
    /// shows the last one's picture, and what moved in that one has still
    /// moved (else it blurs on every other frame).
    #[test]
    fn a_repeated_frame_keeps_what_had_moved() {
        let there = Mat4::from_translation(Vec3::X);
        let mut places = Places::default();
        let mut seen = Vec::new();
        // Frames: a step, a step that moved it, no step twice, a still step,
        // no step.
        for (at, repeated) in [
            (Mat4::IDENTITY, false),
            (there, false),
            (there, true),
            (there, true),
            (there, false),
            (there, true),
        ] {
            let mut q = DrawQueue::new();
            q.with_places(places, repeated);
            q.place("car", 1, &[at]);
            seen.push(q.moved);
            places = q.take_places();
        }
        assert_eq!(seen, [true, true, true, true, false, false]);
    }
}
