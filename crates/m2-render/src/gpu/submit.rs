//! The frame's commands finished, submitted and presented on a thread of
//! their own, while the game gets the next frame ready.
//!
//! wgpu's `CommandEncoder::finish` checks and encodes every command of the
//! frame: about 3 ms of an 8 ms frame on the RTX 4080, on the thread that
//! also ran the game. It runs beside the next frame's tick now.
//!
//! The one rule that makes it safe: a `queue.write_buffer` or
//! `write_texture` runs ahead of the next submission's commands, so one made
//! while a frame is still on its way would change what that frame draws (a
//! mesh freed and its place taken by another). Every write of the backend's
//! goes through [`Submitter`], which holds it until the frame has been
//! submitted. Buffers the frame uses are dropped, never destroyed.
//! `M2_SUBMIT_THREAD=off` submits on the caller's thread.

use std::cell::Cell;
use std::thread::JoinHandle;

/// A write held until the frame on its way has been submitted.
enum Held {
    Buffer(wgpu::Buffer, u64, Vec<u8>),
    Texture {
        texture: wgpu::Texture,
        mip_level: u32,
        data: Vec<u8>,
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    },
}

pub(super) struct Submitter {
    queue: wgpu::Queue,
    threaded: bool,
    thread: Cell<Option<JoinHandle<wgpu::SubmissionIndex>>>,
    /// The submission of a thread joined and not yet [`take`](Self::take)n.
    landed: Cell<Option<wgpu::SubmissionIndex>>,
    /// Whether writes are held; from a frame's [`send`](Self::send) until
    /// [`release`](Self::release).
    holding: bool,
    held: Vec<Held>,
}

impl Submitter {
    pub(super) fn new(queue: wgpu::Queue) -> Self {
        let off = std::env::var("M2_SUBMIT_THREAD").is_ok_and(|v| v == "off");
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        Self {
            queue,
            threaded: !off && cores >= 4,
            thread: Cell::new(None),
            landed: Cell::new(None),
            holding: false,
            held: Vec::new(),
        }
    }

    /// Finishes `frame`, submits it with `overlay` after it, and presents
    /// `surface`. Without the thread, all before returning, and the
    /// submission is there to [`take`](Self::take) either way.
    pub(super) fn send(
        &mut self,
        frame: wgpu::CommandEncoder,
        overlay: Option<wgpu::CommandBuffer>,
        surface: Option<wgpu::SurfaceTexture>,
    ) {
        let queue = self.queue.clone();
        let work = move || {
            let index = queue.submit(std::iter::once(frame.finish()).chain(overlay));
            if let Some(surface) = surface {
                queue.present(surface);
            }
            index
        };
        if self.threaded {
            self.holding = true;
            self.thread.set(Some(std::thread::spawn(work)));
        } else {
            self.landed.set(Some(work()));
        }
    }

    /// Whether a frame sent has not yet been [`take`](Self::take)n.
    pub(super) fn pending(&self) -> bool {
        let thread = self.thread.take();
        let landed = self.landed.take();
        let pending = thread.is_some() || landed.is_some();
        self.thread.set(thread);
        self.landed.set(landed);
        pending
    }

    /// Waits until the frame on its way has been submitted (and presented).
    pub(super) fn wait(&self) {
        if let Some(thread) = self.thread.take() {
            match thread.join() {
                Ok(index) => self.landed.set(Some(index)),
                // Its panic is the frame's: carry it to the caller.
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    }

    /// [`wait`](Self::wait)s, and gives the submission once.
    pub(super) fn take(&mut self) -> Option<wgpu::SubmissionIndex> {
        self.wait();
        self.landed.take()
    }

    /// Makes the writes held, after a [`take`](Self::take).
    pub(super) fn release(&mut self) {
        self.holding = false;
        for held in std::mem::take(&mut self.held) {
            match held {
                Held::Buffer(buffer, offset, data) => {
                    self.queue.write_buffer(&buffer, offset, &data);
                }
                Held::Texture {
                    texture,
                    mip_level,
                    data,
                    layout,
                    size,
                } => write_mip(&self.queue, &texture, mip_level, &data, layout, size),
            }
        }
    }

    pub(super) fn write_buffer(&mut self, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
        if self.holding {
            self.held
                .push(Held::Buffer(buffer.clone(), offset, data.to_vec()));
        } else {
            self.queue.write_buffer(buffer, offset, data);
        }
    }

    /// Writes one whole mip level of `texture`.
    pub(super) fn write_texture(
        &mut self,
        texture: &wgpu::Texture,
        mip_level: u32,
        data: &[u8],
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    ) {
        if self.holding {
            self.held.push(Held::Texture {
                texture: texture.clone(),
                mip_level,
                data: data.to_vec(),
                layout,
                size,
            });
        } else {
            write_mip(&self.queue, texture, mip_level, data, layout, size);
        }
    }
}

fn write_mip(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    mip_level: u32,
    data: &[u8],
    layout: wgpu::TexelCopyBufferLayout,
    size: wgpu::Extent3d,
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        layout,
        size,
    );
}

impl Drop for Submitter {
    /// The frame on its way holds the surface: it goes first.
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

impl std::fmt::Debug for Submitter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Submitter")
            .field("threaded", &self.threaded)
            .field("holding", &self.holding)
            .finish_non_exhaustive()
    }
}
