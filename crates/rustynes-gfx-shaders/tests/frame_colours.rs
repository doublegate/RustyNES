// SPDX-License-Identifier: GPL-3.0-or-later
//! The colours of a picture after the way through the phone renderers' texture and
//! shader, off screen (v3.8.3).
//!
//! Needs a graphics driver; a software one (Mesa's lavapipe) will do. Without any the
//! test says so and passes, unless `RUSTYNES_REQUIRE_GPU` is set, as it is in CI.
#![cfg(feature = "frame-texture")]

use rustynes_gfx_shaders::frame_texture::{FrameTexture, frame_format};
use wgpu::TextureFormat as F;

const W: u32 = 4;
const H: u32 = 2;

async fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await
        .ok()?;
    adapter
        .request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        })
        .await
        .ok()
}

/// Draw `picture` to a surface of format `surface` and read its bytes back.
fn drawn(device: &wgpu::Device, queue: &wgpu::Queue, surface: F, picture: &[u8]) -> Vec<u8> {
    let frame = FrameTexture::new(device, surface, W, H);
    frame.upload(queue, picture);
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(rustynes_gfx_shaders::CRT_WGSL.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(surface.into())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    // The uniforms of a plain blit over the whole surface (`Uniforms` in both
    // renderers): no letterbox, no crop, no filter.
    let mut uniforms = [0f32; 16];
    for one in [0, 1, 4, 6] {
        uniforms[one] = 1.0; // rect.xy, and the crop's v and u scale
    }
    let bytes: Vec<u8> = uniforms.iter().flat_map(|f| f.to_ne_bytes()).collect();
    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&uniform_buf, 0, &bytes);
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&frame.view()),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(
                    &device.create_sampler(&wgpu::SamplerDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: uniform_buf.as_entire_binding(),
            },
        ],
    });
    let size = wgpu::Extent3d {
        width: W,
        height: H,
        depth_or_array_layers: 1,
    };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: surface,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * H),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::GREEN),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(H),
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let mapped = read.get_mapped_range(..).expect("mapped");
    let rows = (0..H as usize).map(|y| &mapped[y * row as usize..][..W as usize * 4]);
    rows.flatten().copied().collect()
}

/// Red stays red on a surface whose bytes begin with blue. Until v3.8.3 it was blue on
/// every iPhone, and on some Android devices with the GPU renderer on.
#[test]
fn red_and_blue_keep_their_places_on_every_surface() {
    let Some((device, queue)) = pollster::block_on(gpu()) else {
        assert!(
            std::env::var_os("RUSTYNES_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
            "no graphics driver, and RUSTYNES_REQUIRE_GPU is set"
        );
        eprintln!("skipped: no graphics driver here");
        return;
    };
    let colours = [
        [0xFF, 0, 0, 0xFF],
        [0, 0, 0xFF, 0xFF],
        [0x6A, 0x6D, 0x40, 0xFF],
        [0x10, 0x80, 0xC0, 0xFF],
    ];
    let picture: Vec<u8> = colours.iter().chain(&colours).flatten().copied().collect();
    for surface in [
        F::Bgra8UnormSrgb,
        F::Bgra8Unorm,
        F::Rgba8UnormSrgb,
        F::Rgba8Unorm,
    ] {
        let blue_first = matches!(surface, F::Bgra8UnormSrgb | F::Bgra8Unorm);
        let bytes = drawn(&device, &queue, surface, &picture);
        for (pixel, colour) in bytes.chunks(4).zip(colours.iter().chain(&colours)) {
            let shown = if blue_first {
                [pixel[2], pixel[1], pixel[0]]
            } else {
                [pixel[0], pixel[1], pixel[2]]
            };
            for (a, b) in shown.iter().zip(colour) {
                assert!(a.abs_diff(*b) <= 1, "{surface:?}: {shown:?} for {colour:?}");
            }
        }
    }
}

#[test]
fn the_texture_has_the_order_of_the_bytes() {
    assert_eq!(frame_format(F::Bgra8UnormSrgb), F::Rgba8UnormSrgb);
    assert_eq!(frame_format(F::Bgra8Unorm), F::Rgba8Unorm);
}
