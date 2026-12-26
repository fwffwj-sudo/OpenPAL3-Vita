//! Optional CPU inspection of the actual ImGui draw lists. No assets are written out.
use radiance::rendering::{
    ComponentFactory, MaterialDef, RenderObjectHandle, RenderTarget, RenderingComponent, Texture,
    TextureDef, VertexBuffer, VideoPlayer,
};
use imgui::TextureId;
use image::{Rgba, RgbaImage};
use imgui::{DrawCmd, DrawData, DrawVert};
use std::{cell::RefCell, collections::HashMap};

thread_local! {
    static TEXTURES: RefCell<HashMap<usize,RgbaImage>> = RefCell::new(HashMap::new());
}

pub(super) fn remember(id: usize, w: u32, h: u32, pixels: &[u8]) {
    if std::env::var_os("PAL3_UI_PREVIEW").is_some() {
        TEXTURES.with(|images| {
            let mut images = images.borrow_mut();
            if id == 101 {
                images.clear();
            }
            images.insert(id, RgbaImage::from_raw(w, h, pixels.to_vec()).unwrap());
        });
    }
}

pub(crate) fn capture(name: &str, data: &DrawData, font: &RgbaImage) {
    if std::env::var_os("PAL3_UI_PREVIEW").is_none() {
        return;
    }
    let [w, h] = data.display_size.map(|d| d as u32);
    let dst = RgbaImage::from_pixel(w, h, Rgba([38, 55, 57, 255]));
    capture_on(name, data, font, dst);
}

pub(crate) fn capture_on(name: &str, data: &DrawData, font: &RgbaImage, mut dst: RgbaImage) {
    let (w, h) = dst.dimensions();
    TEXTURES.with(|images| {
        let images = images.borrow();
        for list in data.draw_lists() {
            for cmd in list.commands() {
                let DrawCmd::Elements {
                    count,
                    cmd_params: p,
                } = cmd
                else {
                    continue;
                };
                let id = p.texture_id.id();
                let texture = if id == 0 { font } else { &images[&id] };
                for idx in list.idx_buffer()[p.idx_offset..p.idx_offset + count].chunks_exact(3) {
                    let verts =
                        std::array::from_fn(|i| list.vtx_buffer()[idx[i] as usize + p.vtx_offset]);
                    triangle(&mut dst, texture, verts, p.clip_rect);
                }
            }
        }
    });
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui/previews");
    std::fs::create_dir_all(&dir).unwrap();
    dst.save(dir.join(format!("{name}-{w}x{h}.png"))).unwrap();
}

fn triangle(dst: &mut RgbaImage, tex: &RgbaImage, v: [DrawVert; 3], clip: [f32; 4]) {
    let edge = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    let [a, b, c] = v.map(|v| v.pos);
    let area = edge(a, b, c);
    if area.abs() < 0.0001 {
        return;
    }
    let bounds = |i: usize, limit: u32| {
        let min = a[i].min(b[i]).min(c[i]).max(clip[i]).max(0.);
        let max = a[i].max(b[i]).max(c[i]).min(clip[i + 2]).min(limit as f32);
        min.floor() as u32..max.ceil() as u32
    };
    for y in bounds(1, dst.height()) {
        for x in bounds(0, dst.width()) {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let weights = [
                edge(b, c, p) / area,
                edge(c, a, p) / area,
                edge(a, b, p) / area,
            ];
            if weights.iter().any(|t| *t < 0.) {
                continue;
            }
            let uv = |i: usize, n: u32| {
                ((v.iter().zip(weights).map(|(v, t)| v.uv[i] * t).sum::<f32>() * n as f32) as u32)
                    .min(n - 1)
            };
            let pixel = tex.get_pixel(uv(0, tex.width()), uv(1, tex.height()));
            let color = |i: usize| {
                pixel[i] as f32
                    * v.iter()
                        .zip(weights)
                        .map(|(v, t)| v.col[i] as f32 * t)
                        .sum::<f32>()
                    / 255.
            };
            let alpha = color(3) / 255.;
            let out = dst.get_pixel_mut(x, y);
            for i in 0..3 {
                out[i] = (out[i] as f32 * (1. - alpha) + color(i) * alpha).round() as u8;
            }
        }
    }
}

pub(crate) struct Images(pub(crate) std::cell::Cell<usize>);
struct CpuTexture(u32, u32);
impl Texture for CpuTexture {
    fn width(&self) -> u32 {
        self.0
    }
    fn height(&self) -> u32 {
        self.1
    }
}
impl ComponentFactory for Images {
    fn create_imgui_texture(
        &self,
        pixels: &[u8],
        _: u32,
        w: u32,
        h: u32,
        _: Option<TextureId>,
    ) -> (Box<dyn Texture>, TextureId) {
        assert_eq!(pixels.len(), w as usize * h as usize * 4);
        self.0.set(self.0.get() + 1);
        remember(self.0.get(), w, h, pixels);
        (Box::new(CpuTexture(w, h)), TextureId::from(self.0.get()))
    }
    fn remove_imgui_texture(&self, _: Option<TextureId>) {}
    fn create_texture(&self, _: &TextureDef) -> Box<dyn Texture> {
        unreachable!()
    }
    fn create_render_object(
        &self,
        _: VertexBuffer,
        _: Vec<u32>,
        _: &MaterialDef,
        _: bool,
    ) -> RenderObjectHandle {
        unreachable!()
    }
    fn create_rendering_component(&self, _: Vec<RenderObjectHandle>) -> RenderingComponent {
        unreachable!()
    }
    fn create_video_player(&self) -> Box<VideoPlayer> {
        unreachable!()
    }
    fn create_render_target(&self, _: u32, _: u32) -> Box<dyn RenderTarget> {
        unreachable!()
    }
}
