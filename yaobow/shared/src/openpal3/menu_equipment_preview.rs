use std::{cell::Cell, io::BufReader, path::Path, rc::Rc};

use anyhow::{Context, Result};
use common::store_ext::StoreExt2;
use crosscom::ComRc;
use fileformats::pol::{PolFile, read_pol};
use image::RgbaImage;
use mini_fs::StoreExt;
use radiance_scripting::{comdef::services::ISprite, services::sprite::SpriteUploader};

use super::{asset_manager::AssetManager, menu_preview::item_paths};

// The menu composites this at 800×600, with a clip around the item pane.
const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

const MODEL_WIDTH: u32 = 104;
const MODEL_HEIGHT: u32 = 86;
const MODEL_CENTER_X: u32 = 63;
const MODEL_CENTER_Y: u32 = 137;
// Leave room for rasterization at the projected bounds and for rounding.
const DEPTH_MARGIN: u32 = 2;
const DEPTH_LEFT: u32 = MODEL_CENTER_X - MODEL_WIDTH / 2 - DEPTH_MARGIN;
const DEPTH_TOP: u32 = MODEL_CENTER_Y - MODEL_HEIGHT / 2 - DEPTH_MARGIN;
const DEPTH_WIDTH: u32 = MODEL_WIDTH + 2 * DEPTH_MARGIN + 1;
const DEPTH_HEIGHT: u32 = MODEL_HEIGHT + 2 * DEPTH_MARGIN + 1;

pub(crate) struct EquipmentPreview {
    assets: Rc<AssetManager>,
    uploader: SpriteUploader,
    requested: Cell<Option<u32>>,
    selected: Option<u32>,
    sprite: Option<ComRc<ISprite>>,
}

impl EquipmentPreview {
    pub(crate) fn new(assets: Rc<AssetManager>, uploader: SpriteUploader) -> Self {
        Self {
            assets,
            uploader,
            requested: Cell::new(None),
            selected: None,
            sprite: None,
        }
    }

    pub(super) fn request(&self, id: u32) -> i32 {
        self.requested.set(Some(id));
        if self.selected == Some(id) {
            self.sprite.as_ref().map_or(0, |sprite| sprite.com_id())
        } else {
            0
        }
    }

    pub(super) fn update(&mut self, open: bool) {
        let selection = self.requested.take().filter(|_| open);
        if selection == self.selected {
            return;
        }
        self.selected = selection;
        self.sprite = selection.and_then(|id| match self.load(id) {
            Ok(preview) => {
                log::info!("PAL3 Vita equipment preview prepared: item {id}");
                Some(preview)
            }
            Err(error) => {
                log::warn!("PAL3 Vita equipment preview unavailable for item {id}: {error:#}");
                None
            }
        });
    }

    fn load(&self, id: u32) -> Result<ComRc<ISprite>> {
        let data = self.assets.stats_data();
        let item = data.item(id).context("unknown equipment")?;
        let (model, texture) = item_paths(item).context("equipment has no model")?;
        let vfs = self.assets.vfs();
        let pol = read_pol(&mut BufReader::new(vfs.open(&model)?))
            .with_context(|| format!("cannot read {model}"))?;
        let dds = Path::new(&texture).with_extension("dds");
        let image = vfs.read_to_end(&dds).ok()
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .or_else(|| {
                vfs.read_to_end(&texture).ok().and_then(|bytes| {
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Tga).ok()
                })
            })
            .map(|image| image.to_rgba8())
            .unwrap_or_else(|| {
                log::warn!("PAL3 Vita equipment preview using untextured model for item {id}: {texture}");
                RgbaImage::from_pixel(1, 1, image::Rgba([205, 188, 154, 255]))
            });
        let pixels = render_thumbnail(&pol, &image).context("model projected no visible triangles")?;
        self.uploader.upload(pixels, WIDTH, HEIGHT).context("invalid preview pixel buffer")
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    x: f32,
    y: f32,
    z: f32,
    u: f32,
    v: f32,
}

fn render_thumbnail(pol: &PolFile, texture: &RgbaImage) -> Option<Vec<u8>> {
    if texture.width() == 0 || texture.height() == 0 {
        return None;
    }
    let (yaw_sin, yaw_cos) = 32_f32.to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = 21_f32.to_radians().sin_cos();
    let mut bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let mut meshes = Vec::with_capacity(pol.meshes.len());
    for mesh in &pol.meshes {
        let mut vertices = Vec::with_capacity(mesh.vertices.len());
        for vertex in &mesh.vertices {
            let p = &vertex.position;
            let x = yaw_cos * p.x + yaw_sin * p.z;
            let yaw_z = yaw_cos * p.z - yaw_sin * p.x;
            let y = pitch_sin * yaw_z - pitch_cos * p.y;
            let z = pitch_cos * yaw_z + pitch_sin * p.y;
            let [u, v] = [vertex.tex_coord.u, vertex.tex_coord.v];
            if ![x, y, z, u, v].into_iter().all(f32::is_finite) {
                return None;
            }
            bounds[0] = bounds[0].min(x);
            bounds[1] = bounds[1].min(y);
            bounds[2] = bounds[2].max(x);
            bounds[3] = bounds[3].max(y);
            vertices.push(Vertex { x, y, z, u, v });
        }
        meshes.push(vertices);
    }
    let [left, top, right, bottom] = bounds;
    let scale = (MODEL_WIDTH as f32 / (right - left)).min(MODEL_HEIGHT as f32 / (bottom - top));
    if !scale.is_finite() || scale <= 0. {
        return None;
    }
    let mut depth = vec![f32::NEG_INFINITY; (DEPTH_WIDTH * DEPTH_HEIGHT) as usize];
    let mut rgba = vec![0; (WIDTH * HEIGHT * 4) as usize];
    let mut painted = false;
    for (mesh, mut vertices) in pol.meshes.iter().zip(meshes) {
        for vertex in &mut vertices {
            vertex.x = MODEL_CENTER_X as f32 + (vertex.x - (left + right) * 0.5) * scale;
            vertex.y = MODEL_CENTER_Y as f32 + (vertex.y - (top + bottom) * 0.5) * scale;
        }
        for info in &mesh.material_info {
            for triangle in &info.triangles {
                let [Some(a), Some(b), Some(c)] = triangle.indices.map(|i| vertices.get(usize::from(i))) else {
                    continue;
                };
                let area = edge(a, b, c.x, c.y);
                if area.abs() < f32::EPSILON {
                    continue;
                }
                let min_x = a.x.min(b.x).min(c.x).floor().max(DEPTH_LEFT as f32) as u32;
                let max_x = a.x.max(b.x).max(c.x).ceil().min((DEPTH_LEFT + DEPTH_WIDTH - 1) as f32) as u32;
                let min_y = a.y.min(b.y).min(c.y).floor().max(DEPTH_TOP as f32) as u32;
                let max_y = a.y.max(b.y).max(c.y).ceil().min((DEPTH_TOP + DEPTH_HEIGHT - 1) as f32) as u32;
                for y in min_y..=max_y {
                    let depth_row = (y - DEPTH_TOP) * DEPTH_WIDTH;
                    for x in min_x..=max_x {
                        let px = x as f32 + 0.5;
                        let py = y as f32 + 0.5;
                        let wa = edge(b, c, px, py) / area;
                        let wb = edge(c, a, px, py) / area;
                        let wc = 1. - wa - wb;
                        if wa < 0. || wb < 0. || wc < 0. {
                            continue;
                        }
                        let z = wa * a.z + wb * b.z + wc * c.z;
                        let depth_offset = (depth_row + x - DEPTH_LEFT) as usize;
                        if z <= depth[depth_offset] {
                            continue;
                        }
                        let u = (wa * a.u + wb * b.u + wc * c.u).rem_euclid(1.);
                        let v = (wa * a.v + wb * b.v + wc * c.v).rem_euclid(1.);
                        let tx = ((u * texture.width() as f32) as u32).min(texture.width() - 1);
                        let ty = ((v * texture.height() as f32) as u32).min(texture.height() - 1);
                        let mut color = texture.get_pixel(tx, ty).0;
                        if info.use_alpha != 0 && color[3] < 128 {
                            continue;
                        }
                        color[3] = 255;
                        depth[depth_offset] = z;
                        let offset = (y * WIDTH + x) as usize;
                        rgba[offset * 4..offset * 4 + 4].copy_from_slice(&color);
                        painted = true;
                    }
                }
            }
        }
    }
    painted.then_some(rgba)
}

fn edge(a: &Vertex, b: &Vertex, x: f32, y: f32) -> f32 {
    (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)
}
