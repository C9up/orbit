//! orbit's addition: buffers as large as the scene needs, instead of fixed ones
//! that hold the largest scenes vello is tested with (about 180 MB).
//!
//! The GPU counts what each frame needed, whether it had it or not. A frame
//! that lacked room leaves the target as it was.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use vello_encoding::{BufferSize, BumpAllocators, RenderConfig};
use wgpu::{Buffer, Device, MapMode, Queue, TextureView};

use crate::low_level::Render;
use crate::wgpu_engine::ExternalResource;
use crate::{RenderParams, Renderer, Result, Scene};

/// `PTCL_INITIAL_ALLOC` in shader/shared/ptcl.wgsl: what each tile has before
/// `BumpAllocators::ptcl` counts.
const PTCL_PER_TILE: u32 = 64;

pub(crate) fn apply(room: &BumpAllocators, config: &mut RenderConfig, bin_data_start: u32) {
    let (sizes, gpu) = (&mut config.buffer_sizes, &mut config.gpu);
    let tiles = gpu.width_in_tiles * gpu.height_in_tiles;
    // No shader checks this one: a segment is written for each one counted.
    let segments = room.segments.max(room.seg_counts);
    sizes.bin_data = BufferSize::new(bin_data_start + room.binning);
    sizes.ptcl = BufferSize::new(tiles * PTCL_PER_TILE + room.ptcl);
    sizes.tiles = BufferSize::new(room.tile);
    sizes.seg_counts = BufferSize::new(room.seg_counts);
    sizes.segments = BufferSize::new(segments);
    sizes.blend_spill = BufferSize::new(room.blend);
    sizes.lines = BufferSize::new(room.lines);
    gpu.binning_size = room.binning;
    gpu.ptcl_size = sizes.ptcl.len();
    gpu.tiles_size = sizes.tiles.len();
    gpu.seg_counts_size = sizes.seg_counts.len();
    gpu.segments_size = sizes.segments.len();
    gpu.blend_size = sizes.blend_spill.len();
    gpu.lines_size = sizes.lines.len();
}

const WAITING: u8 = 0;
const READY: u8 = 1;
const LOST: u8 = 2;

/// What a frame needed, once the GPU has drawn it.
#[derive(Debug)]
pub struct Usage {
    buffer: Buffer,
    state: Arc<AtomicU8>,
}

impl Usage {
    /// The GPU is done with the frame, or will never be.
    pub fn is_ready(&self) -> bool {
        self.state.load(Ordering::Acquire) != WAITING
    }

    /// `failed` is not 0 when the frame lacked room and was not drawn. The
    /// counts of the stages after the one that failed are then too low.
    pub fn read(self) -> Option<BumpAllocators> {
        if self.state.load(Ordering::Acquire) != READY {
            return None;
        }
        let mapped = self.buffer.slice(..).get_mapped_range().ok()?;
        Some(bytemuck::pod_read_unaligned(
            &mapped[..size_of::<BumpAllocators>()],
        ))
    }
}

impl Renderer {
    /// [`render_to_texture`](Self::render_to_texture) in buffers of the given
    /// sizes, in elements. Poll the device for the answer.
    pub fn render_in_room(
        &mut self,
        device: &Device,
        queue: &Queue,
        scene: &Scene,
        texture: &TextureView,
        params: &RenderParams,
        room: &BumpAllocators,
    ) -> Result<Option<Usage>> {
        let mut render = Render::new();
        let mut recording = render.render_encoding_coarse(
            scene.encoding(),
            &mut self.resolver,
            &self.shaders,
            &mut self.image_atlas,
            params,
            true,
            Some(room),
        );
        let target = render.out_image();
        let bump = render.bump_buf();
        render.record_fine(&self.shaders, &mut recording);
        self.engine.run_recording(
            device,
            queue,
            &recording,
            &[ExternalResource::Image(target, texture)],
            "render_in_room",
            #[cfg(feature = "wgpu-profiler")]
            &mut self.profiler,
        )?;
        Ok(self.engine.take_download(bump).map(|buffer| {
            let state = Arc::new(AtomicU8::new(WAITING));
            let set = Arc::clone(&state);
            buffer.slice(..).map_async(MapMode::Read, move |mapped| {
                set.store(if mapped.is_ok() { READY } else { LOST }, Ordering::Release);
            });
            Usage { buffer, state }
        }))
    }

    /// Free the buffers kept from earlier frames, once their sizes changed.
    pub fn forget_buffers(&mut self) {
        self.engine.clear_pool();
    }
}
