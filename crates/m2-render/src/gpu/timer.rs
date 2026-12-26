//! GPU time per frame stage, from timestamp queries written between the
//! stages of a frame's command encoder ([`GpuTimer`]). Read back a few
//! frames late (the GPU runs behind), summed until taken
//! ([`GpuTimer::take`]). The CPU's time encoding each stage is summed
//! alongside, with the time from the last stage to the end of the
//! submit as [`CPU_SUBMIT`]. Needs the device's `TIMESTAMP_QUERY` and
//! `TIMESTAMP_QUERY_INSIDE_ENCODERS`; without them there is no timer.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

/// The stages of a frame, in order, each timed from the mark before it.
pub const STAGES: [&str; 5] = ["shadows", "world", "water", "glows", "post"];

/// [`GpuTimes::cpu`]'s entry for the CPU from the end of the last stage
/// to the command buffer finished.
pub const CPU_FINISH: usize = STAGES.len();
/// [`GpuTimes::cpu`]'s last entry: the CPU from the command buffer
/// finished to the end of the frame's submit.
pub const CPU_SUBMIT: usize = STAGES.len() + 1;

/// Marks a frame writes: one before the first stage and one after each.
const MARKS: u32 = STAGES.len() as u32 + 1;

/// Read-back buffers: frames whose times may be in flight at once.
const RING: usize = 4;

/// A read-back buffer's state.
const FREE: u8 = 0;
const WRITTEN: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;
const FAILED: u8 = 4;

/// The GPU time of a frame's stages, summed over `frames` frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuTimes {
    pub frames: u32,
    /// Milliseconds in each of [`STAGES`], summed over the frames.
    pub stages: [f64; STAGES.len()],
    /// Frames whose CPU encoding was timed.
    pub cpu_frames: u32,
    /// The CPU's milliseconds encoding each of [`STAGES`], then
    /// [`CPU_FINISH`] and [`CPU_SUBMIT`], summed over `cpu_frames`.
    pub cpu: [f64; STAGES.len() + 2],
    /// Milliseconds in each of [`STAGES`] of the slowest frame.
    pub slowest: [f64; STAGES.len()],
}

impl GpuTimes {
    /// Milliseconds a frame, all stages.
    pub fn per_frame(&self) -> f64 {
        if self.frames == 0 {
            return 0.0;
        }
        self.stages.iter().sum::<f64>() / f64::from(self.frames)
    }

    /// Adds one frame's marks (ticks), `period` nanoseconds a tick. A
    /// frame whose marks run backwards (the counter reset) is left out.
    fn add(&mut self, marks: &[u64], period: f64) {
        if marks.windows(2).any(|w| w[1] < w[0]) {
            return;
        }
        let mut one = [0.0; STAGES.len()];
        for (ms, w) in one.iter_mut().zip(marks.windows(2)) {
            *ms = (w[1] - w[0]) as f64 * period / 1.0e6;
        }
        for (sum, ms) in self.stages.iter_mut().zip(one) {
            *sum += ms;
        }
        self.keep_slowest(one);
        self.frames += 1;
    }

    /// Keeps `stages` as the slowest frame's if it took longer.
    pub fn keep_slowest(&mut self, stages: [f64; STAGES.len()]) {
        if stages.iter().sum::<f64>() > self.slowest.iter().sum::<f64>() {
            self.slowest = stages;
        }
    }
}

struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// The frame whose times it holds ([`Inner::frame`]).
    frame: std::cell::Cell<u64>,
}

struct Inner {
    /// The slot the frame being encoded writes to, if one was free.
    current: Option<usize>,
    times: GpuTimes,
    /// When the CPU began the stage it is encoding.
    lap: Option<Instant>,
    /// A running average of the whole frame's GPU milliseconds, kept when
    /// the times are read back (0 before the first frame).
    smoothed: f32,
    /// Frames begun so far.
    frame: u64,
    /// The newest frame read back: its number and stages' milliseconds.
    last: Option<(u64, [f64; STAGES.len()])>,
}

/// Times a frame's stages on the GPU (see the module docs).
pub struct GpuTimer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    slots: Vec<Slot>,
    /// Nanoseconds a timestamp tick.
    period: f64,
    inner: RefCell<Inner>,
}

impl std::fmt::Debug for GpuTimer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuTimer")
            .field("period", &self.period)
            .finish_non_exhaustive()
    }
}

/// The features a [`GpuTimer`] needs.
pub fn features() -> wgpu::Features {
    wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
}

impl GpuTimer {
    /// A timer for `device`, if it has [`features`] and `M2_GPU_TIMING`
    /// isn't `off`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(features())
            || std::env::var("M2_GPU_TIMING").is_ok_and(|v| v == "off")
        {
            return None;
        }
        let bytes = u64::from(MARKS) * wgpu::QUERY_SIZE as u64;
        let set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("frame timer"),
            ty: wgpu::QueryType::Timestamp,
            count: MARKS,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame timer resolve"),
            size: bytes,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let slots = (0..RING)
            .map(|_| Slot {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("frame timer read-back"),
                    size: bytes,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                state: Arc::new(AtomicU8::new(FREE)),
                frame: std::cell::Cell::new(0),
            })
            .collect();
        Some(Self {
            set,
            resolve,
            slots,
            period: f64::from(queue.get_timestamp_period()),
            inner: RefCell::new(Inner {
                current: None,
                times: GpuTimes::default(),
                lap: None,
                smoothed: 0.0,
                frame: 0,
                last: None,
            }),
        })
    }

    /// Starts timing the frame `encoder` holds, if a read-back buffer is
    /// free (else the frame goes untimed).
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder) {
        let free = self
            .slots
            .iter()
            .position(|s| s.state.load(Ordering::Acquire) == FREE);
        let mut inner = self.inner.borrow_mut();
        inner.current = free;
        inner.frame += 1;
        if let Some(i) = free {
            self.slots[i].frame.set(inner.frame);
        }
        inner.lap = Some(Instant::now());
        drop(inner);
        if free.is_some() {
            encoder.write_timestamp(&self.set, 0);
        }
    }

    /// Ends stage `stage` (an index into [`STAGES`]).
    pub fn mark(&self, encoder: &mut wgpu::CommandEncoder, stage: usize) {
        self.lap(stage);
        if self.inner.borrow().current.is_some() {
            encoder.write_timestamp(&self.set, stage as u32 + 1);
        }
    }

    /// The frame's command buffer is finished (CPU time only).
    pub fn finished(&self) {
        self.lap(CPU_FINISH);
    }

    /// Copies the frame's marks out to its read-back buffer.
    pub fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(i) = self.inner.borrow().current else {
            return;
        };
        encoder.resolve_query_set(&self.set, 0..MARKS, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.slots[i].buffer, 0, None);
        self.slots[i].state.store(WRITTEN, Ordering::Release);
    }

    /// After the frame's commands are submitted: asks for its read-back
    /// buffer, and takes in the times of earlier frames that have come
    /// back.
    pub fn after_submit(&self, device: &wgpu::Device) {
        if self.lap(CPU_SUBMIT) {
            self.inner.borrow_mut().times.cpu_frames += 1;
        }
        for s in &self.slots {
            if s.state
                .compare_exchange(WRITTEN, MAPPING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let state = s.state.clone();
                s.buffer.map_async(wgpu::MapMode::Read, .., move |r| {
                    state.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
                });
            }
        }
        let _ = device.poll(wgpu::PollType::Poll);
        let mut inner = self.inner.borrow_mut();
        for s in &self.slots {
            match s.state.load(Ordering::Acquire) {
                MAPPED => {
                    if let Ok(view) = s.buffer.get_mapped_range(..) {
                        let marks: Vec<u64> = view
                            .chunks_exact(8)
                            .map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))
                            .collect();
                        drop(view);
                        if let (Some(first), Some(last)) = (marks.first(), marks.last())
                            && last >= first
                        {
                            let ms = (last - first) as f32 * self.period as f32 / 1.0e6;
                            inner.smoothed = if inner.smoothed > 0.0 {
                                inner.smoothed * 0.95 + ms * 0.05
                            } else {
                                ms
                            };
                        }
                        let mut one = GpuTimes::default();
                        one.add(&marks, self.period);
                        let frame = s.frame.get();
                        if one.frames > 0 && inner.last.is_none_or(|(f, _)| f < frame) {
                            inner.last = Some((frame, one.stages));
                        }
                        inner.times.add(&marks, self.period);
                    }
                    s.buffer.unmap();
                    s.state.store(FREE, Ordering::Release);
                }
                FAILED => s.state.store(FREE, Ordering::Release),
                _ => {}
            }
        }
    }

    /// Adds the CPU's time since the last lap to entry `i` of
    /// [`GpuTimes::cpu`] and starts the next; ends the frame's laps at
    /// [`CPU_SUBMIT`]. False outside a frame.
    fn lap(&self, i: usize) -> bool {
        let mut inner = self.inner.borrow_mut();
        let Some(lap) = inner.lap else {
            return false;
        };
        inner.times.cpu[i] += lap.elapsed().as_secs_f64() * 1000.0;
        inner.lap = (i < CPU_SUBMIT).then(Instant::now);
        true
    }

    /// The whole frame's GPU milliseconds, as a running average over the
    /// frames read back (0 before the first; survives [`take`](Self::take)).
    pub fn smoothed_ms(&self) -> f32 {
        self.inner.borrow().smoothed
    }

    /// The stages' milliseconds of the newest frame read back, and how
    /// many frames ago it was begun.
    pub fn last(&self) -> Option<([f64; STAGES.len()], u64)> {
        let inner = self.inner.borrow();
        inner.last.map(|(f, stages)| (stages, inner.frame - f))
    }

    /// The times summed since last taken.
    pub fn take(&self) -> GpuTimes {
        std::mem::take(&mut self.inner.borrow_mut().times)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_times_are_the_gaps_between_marks() {
        let mut t = GpuTimes::default();
        // 1 ns a tick: 1 ms, 2 ms, 0, 0.5 ms, 3 ms.
        t.add(
            &[0, 1_000_000, 3_000_000, 3_000_000, 3_500_000, 6_500_000],
            1.0,
        );
        assert_eq!(t.frames, 1);
        assert!((t.stages[0] - 1.0).abs() < 1e-9);
        assert!((t.stages[4] - 3.0).abs() < 1e-9);
        assert!((t.per_frame() - 6.5).abs() < 1e-9);
        // A slower frame's stages are kept whole, a quicker one's not.
        t.add(&[0, 0, 9_000_000, 9_000_000, 9_000_000, 9_000_000], 1.0);
        t.add(
            &[0, 1_000_000, 1_000_000, 1_000_000, 1_000_000, 1_000_000],
            1.0,
        );
        assert_eq!(t.slowest, [0.0, 9.0, 0.0, 0.0, 0.0]);
        assert_eq!(t.frames, 3);
        // A counter that ran backwards is left out.
        t.add(&[5, 4, 6, 7, 8, 9], 1.0);
        assert_eq!(t.frames, 3);
    }
}
