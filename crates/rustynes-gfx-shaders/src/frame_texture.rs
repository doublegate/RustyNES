// SPDX-License-Identifier: GPL-3.0-or-later
//! The texture a renderer puts the console's picture into, for the two phone renderers
//! (v3.8.3; feature `frame-texture`).
//!
//! The core's picture is R, G, B, A in memory. A surface has the order its system likes:
//! blue first on Apple's Metal layers and on some Android devices. Until v3.8.3 both
//! renderers gave the texture the SURFACE's format, so on those devices red and blue
//! changed places in every picture. The texture's format follows from the bytes, and
//! only whether it is sRGB from the surface: then decoding the texture and encoding the
//! surface cancel out, whatever the surface's order.

/// The format of a texture that holds R, G, B, A bytes and is drawn to a surface of
/// format `surface` with its colours unchanged.
#[must_use]
pub fn frame_format(surface: wgpu::TextureFormat) -> wgpu::TextureFormat {
    if surface.is_srgb() {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    }
}

/// A texture of the console's picture, or of an HD pack's larger one.
pub struct FrameTexture {
    texture: wgpu::Texture,
}

impl FrameTexture {
    /// An empty one of `width` by `height` for a surface of format `surface`.
    #[must_use]
    pub fn new(
        device: &wgpu::Device,
        surface: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nes framebuffer"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: frame_format(surface),
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self { texture }
    }

    /// The view a shader samples.
    #[must_use]
    pub fn view(&self) -> wgpu::TextureView {
        self.texture
            .create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// Put a picture of R, G, B, A bytes in, `width * height * 4` of them.
    pub fn upload(&self, queue: &wgpu::Queue, rgba: &[u8]) {
        let size = self.texture.size();
        queue.write_texture(
            self.texture.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: Some(size.height),
            },
            size,
        );
    }
}
