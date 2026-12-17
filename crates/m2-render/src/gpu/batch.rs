//! Draws of one state gathered into one indirect call: a frame's thousands
//! of draws change state a few hundred times, and each draw recorded by
//! itself costs the CPU on its way to the driver.

use std::cell::RefCell;

use super::{BackendError, Geometry, RecordedDraw, WgpuBackend, wgpu, wgpu_index_format};

/// Bytes of one indexed draw's arguments: index count, instance count,
/// first index, base vertex, first instance.
pub(super) const ARGS_SIZE: u64 = 20;

/// The frame's draw arguments, where the adapter takes them: written to
/// `buffer` before the frame's commands are submitted.
#[derive(Debug)]
pub(super) struct Indirect {
    pub(super) buffer: wgpu::Buffer,
    pub(super) args: RefCell<Vec<[u32; 5]>>,
}

impl Indirect {
    pub(super) fn new(device: &wgpu::Device, draws: u64) -> Self {
        Self {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("draw arguments"),
                size: draws * ARGS_SIZE,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            args: RefCell::default(),
        }
    }

    /// Whether the adapter draws from a buffer as it is: Vulkan with first
    /// instances. On Direct3D 12 wgpu has to rewrite the arguments for the
    /// instance index to start where they say. `M2_INDIRECT=off` draws one
    /// at a time.
    pub(super) fn supported(info: &wgpu::AdapterInfo, features: wgpu::Features) -> bool {
        info.backend == wgpu::Backend::Vulkan
            && features.contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
            && std::env::var("M2_INDIRECT").map_or(true, |v| v != "off")
    }
}

/// What a pass has bound, and its draws not yet issued.
#[derive(Debug, Default)]
pub(super) struct Run {
    pub(super) material: Option<u64>,
    vertices: Option<u32>,
    indices: Option<u32>,
    /// The first of the pending arguments, when there are any.
    start: Option<usize>,
}

/// Adds a draw to the arguments, into the last of the run's when it draws
/// the same geometry with the instances that follow.
fn push(args: &mut Vec<[u32; 5]>, run_start: Option<usize>, draw: [u32; 5]) {
    let [count, instances, first, base, first_instance] = draw;
    if run_start.is_some()
        && let Some(last) = args.last_mut()
        && last[0] == count
        && last[2] == first
        && last[3] == base
        && last[4] + last[1] == first_instance
    {
        last[1] += instances;
        return;
    }
    args.push(draw);
}

impl WgpuBackend {
    /// Issues `run`'s pending draws; called before the pass's state changes
    /// and at its end.
    pub(super) fn flush(&self, pass: &mut wgpu::RenderPass<'_>, run: &mut Run) {
        let (Some(indirect), Some(start)) = (&self.indirect, run.start.take()) else {
            return;
        };
        let count = indirect.args.borrow().len() - start;
        pass.multi_draw_indexed_indirect(&indirect.buffer, start as u64 * ARGS_SIZE, count as u32);
    }

    /// Draws `d`'s geometry, binding its vertex and index pages if they
    /// aren't bound already. An indexed draw may wait in `run` to be
    /// issued with those that follow it.
    pub(super) fn draw_geometry(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        d: &RecordedDraw,
        run: &mut Run,
    ) -> Result<(), BackendError> {
        let vb = self.vertex_buffers.get(d.vertex_buffer.0)?;
        if run.vertices != Some(vb.range.page) {
            let page = self
                .vertex_pools
                .get(&vb.desc.layout.stride().max(1))
                .and_then(|p| p.buffer(vb.range.page))
                .ok_or(BackendError::Unsupported("vertex page gone"))?;
            self.flush(pass, run);
            pass.set_vertex_buffer(0, page.slice(..));
            run.vertices = Some(vb.range.page);
        }
        let instances = d.first_slot..d.first_slot + d.instances;
        match d.geometry {
            Geometry::Vertices { first, count } => {
                self.flush(pass, run);
                let first = first + vb.base_vertex;
                pass.draw(first..first + count, instances);
            }
            Geometry::Indexed {
                buffer,
                first,
                count,
                base_vertex,
            } => {
                let ib = self.index_buffers.get(buffer.0)?;
                if run.indices != Some(ib.range.page) {
                    let page = self
                        .index_pools
                        .get(&ib.desc.format)
                        .and_then(|p| p.buffer(ib.range.page))
                        .ok_or(BackendError::Unsupported("index page gone"))?;
                    self.flush(pass, run);
                    pass.set_index_buffer(page.slice(..), wgpu_index_format(ib.desc.format));
                    run.indices = Some(ib.range.page);
                }
                let first = first + ib.first_index;
                let base_vertex = base_vertex + vb.base_vertex as i32;
                if let Some(indirect) = &self.indirect {
                    let mut args = indirect.args.borrow_mut();
                    let start = run.start;
                    run.start = Some(start.unwrap_or(args.len()));
                    push(
                        &mut args,
                        start,
                        [
                            count,
                            d.instances,
                            first,
                            base_vertex.cast_unsigned(),
                            d.first_slot,
                        ],
                    );
                } else {
                    pass.draw_indexed(first..first + count, base_vertex, instances);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::push;

    #[test]
    fn the_same_geometry_with_following_instances_is_one_draw() {
        let mut args = Vec::new();
        push(&mut args, None, [6, 1, 0, 0, 0]);
        push(&mut args, Some(0), [6, 2, 0, 0, 1]);
        // Other geometry, a gap in the instances, and a new run each start
        // a draw of their own.
        push(&mut args, Some(0), [3, 1, 6, 0, 3]);
        push(&mut args, Some(0), [3, 1, 6, 0, 9]);
        push(&mut args, None, [3, 1, 6, 0, 10]);
        assert_eq!(
            args,
            [
                [6, 3, 0, 0, 0],
                [3, 1, 6, 0, 3],
                [3, 1, 6, 0, 9],
                [3, 1, 6, 0, 10]
            ]
        );
    }
}
