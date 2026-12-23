use vello::kurbo::{Affine, Circle, Rect};
use vello::peniko::{Color, Fill, Mix};
use vello::util::RenderContext;
use vello::wgpu;
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};

use super::*;

const BINDING: u64 = 128 << 20;

#[test]
fn grows_to_what_a_frame_lacked() {
    let mut room = Room::new(BINDING);
    let had = room.now;
    let mut used = [10; COUNTERS];
    used[6] = 100_000;
    assert_eq!(room.learn(&used, true, &had), Outcome::Again);
    assert_eq!((room.now[6], room.now[0]), (131_072, FIRST));
    // A frame sent before that is no reason to grow again.
    let grown = room.now;
    assert_eq!(room.learn(&used, true, &had), Outcome::Again);
    assert_eq!(room.now, grown);
}

#[test]
fn grows_even_when_the_counts_do_not_say_why_then_gives_up() {
    let mut room = Room::new(BINDING);
    let had = room.now;
    assert_eq!(room.learn(&[0; COUNTERS], true, &had), Outcome::Again);
    assert_eq!(room.now[0], FIRST * 2);
    for _ in 0..40 {
        let had = room.now;
        room.learn(&[u32::MAX; COUNTERS], true, &had);
    }
    let had = room.now;
    let outcome = room.learn(&[u32::MAX; COUNTERS], true, &had);
    assert_eq!(outcome, Outcome::TooLarge);
    for (elements, bytes) in room.now.iter().zip(BYTES) {
        assert!(u64::from(*elements) * bytes as u64 <= BINDING / 2);
    }
}

#[test]
fn gives_room_back_after_a_while_and_not_before() {
    let mut room = Room::new(BINDING);
    room.now[6] = 1 << 20;
    let had = room.now;
    let mut used = [0; COUNTERS];
    used[6] = 20_000;
    for _ in 1..PATIENCE {
        room.learn(&used, false, &had);
    }
    assert_eq!(room.now, had);
    room.learn(&used, false, &had);
    assert_eq!((room.now[6], room.now[0]), (1 << 15, LEAST));
    // Steady from there.
    let settled = room.now;
    for _ in 0..PATIENCE * 3 {
        room.learn(&used, false, &settled);
    }
    assert_eq!(room.now, settled);
}

/// Every kind of buffer in use: curves, many tiles, deep layers.
fn dense() -> Scene {
    let mut scene = Scene::new();
    for i in 0..3000 {
        let (x, y) = (f64::from(i % 60) * 4.3, f64::from(i / 60) * 5.1);
        let color = Color::from_rgb8((i % 251) as u8, (i % 83 * 3) as u8, 160);
        let circle = Circle::new((x, y), 3.0 + f64::from(i % 7));
        scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &circle);
    }
    let all = Rect::new(0.0, 0.0, 256.0, 256.0);
    for i in 0..8 {
        let at = Affine::translate((f64::from(i) * 5.0, 0.0));
        scene.push_layer(Fill::NonZero, Mix::Multiply, 0.9, at, &all);
        let color = Color::from_rgb8(255, 200 + i as u8, 220);
        scene.fill(Fill::NonZero, at, color, None, &all);
    }
    for _ in 0..8 {
        scene.pop_layer();
    }
    scene
}

struct Bench {
    context: RenderContext,
    renderer: Renderer,
    target: wgpu::Texture,
}

const SIDE: u32 = 256;

impl Bench {
    /// None on a machine without a GPU, not even a software one.
    fn new() -> Option<Bench> {
        let mut context = RenderContext::new();
        let id = pollster::block_on(context.device(None))?;
        assert_eq!(id, 0);
        let device = &context.devices[id].device;
        let options = RendererOptions {
            antialiasing_support: AaSupport::area_only(),
            ..RendererOptions::default()
        };
        let renderer = Renderer::new(device, options).unwrap();
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: SIDE,
                height: SIDE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Some(Bench {
            context,
            renderer,
            target,
        })
    }

    fn draw(&mut self, scene: &Scene, room: &mut Room) -> Outcome {
        let gpu = &self.context.devices[0];
        let usage = self
            .renderer
            .render_in_room(
                &gpu.device,
                &gpu.queue,
                scene,
                &self.target.create_view(&Default::default()),
                &RenderParams {
                    base_color: Color::WHITE,
                    width: SIDE,
                    height: SIDE,
                    antialiasing_method: AaConfig::Area,
                },
                &room.sizes(),
            )
            .unwrap();
        room.sent(usage);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        room.collect().unwrap()
    }

    fn pixels(&self) -> Vec<u8> {
        let gpu = &self.context.devices[0];
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIDE * SIDE * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIDE * 4),
                    rows_per_image: None,
                },
            },
            self.target.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let pixels = buffer.slice(..).get_mapped_range().unwrap().to_vec();
        pixels
    }
}

#[test]
fn a_scene_that_lacks_room_ends_up_drawn_whole() {
    let Some(mut bench) = Bench::new() else {
        eprintln!("skipped: no GPU");
        return;
    };
    let scene = dense();
    // vello's own sizes.
    let mut plenty = Room::new(BINDING);
    plenty.now = [
        1 << 18,
        1 << 23,
        1 << 21,
        1 << 21,
        1 << 21,
        1 << 20,
        1 << 21,
    ];
    assert_eq!(bench.draw(&scene, &mut plenty), Outcome::Drawn);
    let expected = bench.pixels();
    let mut plain = Scene::new();
    let all = Rect::new(0.0, 0.0, 256.0, 256.0);
    let color = Color::from_rgb8(1, 2, 3);
    plain.fill(Fill::NonZero, Affine::IDENTITY, color, None, &all);
    // Short of one buffer at a time, then of all.
    for short in 0..=COUNTERS {
        assert_eq!(bench.draw(&plain, &mut plenty), Outcome::Drawn);
        let before = bench.pixels();
        let mut room = Room::new(BINDING);
        room.now = std::array::from_fn(|i| {
            if short == i || short == COUNTERS {
                1
            } else {
                plenty.now[i]
            }
        });
        // Alone it is never short: apply() gives it `seg_counts`'s size.
        let mut tries = 0;
        while bench.draw(&scene, &mut room) != Outcome::Drawn {
            // Not drawn: what was shown stays.
            assert!(bench.pixels() == before, "short of {short}");
            tries += 1;
            assert!(tries < 10, "short of {short}");
        }
        assert_eq!(tries > 0, short != 4, "short of {short}");
        assert!(bench.pixels() == expected, "short of {short}");
    }
}
