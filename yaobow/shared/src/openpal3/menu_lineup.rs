//! A transparent, cached lineup layer. Both renderers use this path because
//! VitaGL cannot render a secondary scene into a menu texture.
use super::{combat::arena::party_battle_model, states::party::PartyState};
use common::store_ext::StoreExt2;
use crosscom::ComRc;
use image::RgbaImage;
use mini_fs::MiniFs;
use radiance_scripting::{comdef::services::ISprite, services::sprite::SpriteUploader};
use std::{cell::Cell, io::Cursor, rc::Rc};

const DIR: &str = "/basedata/basedata/ui/GameMainUI/Lineup";
const WIDTH: u32 = 512;
const HEIGHT: u32 = 448;
type Slots = [Option<usize>; 6];
// Water, fire, wind, thunder, earth, center. Coordinates on the 800×600 page.
const FEET: [[f32; 2]; 6] = [
    [346., 259.],
    [453., 309.],
    [248., 387.],
    [406., 396.],
    [231., 297.],
    [336., 326.],
];
const YAW: [f32; 6] = [180., 100., -36., 35., -136., 0.];

pub(super) struct Lineup {
    vfs: Rc<MiniFs>,
    uploader: SpriteUploader,
    requested: Cell<Option<Slots>>,
    selected: Option<Slots>,
    sprite: Option<ComRc<ISprite>>,
}

impl Lineup {
    pub fn new(vfs: Rc<MiniFs>, uploader: SpriteUploader) -> Self {
        Self {
            vfs,
            uploader,
            requested: Cell::new(None),
            selected: None,
            sprite: None,
        }
    }

    pub fn request(&self, party: &PartyState) -> i32 {
        let mut slots = [None; 6];
        for role in party.members() {
            if let Some(slot @ 1..=6) = party.formation_slot(role) {
                slots[slot as usize - 1] = Some(role as usize);
            }
        }
        self.requested.set(Some(slots));
        if self.selected == Some(slots) {
            self.sprite.as_ref().map_or(0, |p| p.com_id())
        } else {
            0
        }
    }

    pub fn update(&mut self, open: bool) {
        let selection = self.requested.take().filter(|_| open);
        if selection == self.selected {
            return;
        }
        self.selected = selection;
        self.sprite = selection.and_then(|slots| {
            let layer = render(&self.vfs, slots);
            if layer.is_none() {
                log::warn!("PAL3 lineup assets unavailable, using portrait controls");
            }
            self.uploader.upload(layer?.into_raw(), WIDTH, HEIGHT)
        });
    }
}

fn texture(vfs: &MiniFs, path: &str) -> Option<RgbaImage> {
    let bytes = vfs.read_to_end(path).ok()?;
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Tga)
        .ok()
        .map(|img| img.into_rgba8())
        .filter(|img| img.width() > 0 && img.height() > 0)
}

fn project_ring(vfs: &MiniFs) -> Option<RgbaImage> {
    // wl.pol is a single flat textured plane. Invert the perspective fit
    // of its UVs to the reference, sampling only the visible panel.
    let mut layer = RgbaImage::new(WIDTH, HEIGHT);
    let ring = texture(vfs, &format!("{DIR}/wl.tga"))?;
    for (x, y, p) in layer.enumerate_pixels_mut() {
        let x = (x as f32 + 80.5) * 1.28;
        let y = (y as f32 + 64.5) * 1.28;
        let b = 0.000476 * x - 0.26613;
        let d = 0.000476 * y + 0.22477;
        let det = 0.69138 * d - 0.03868 * b;
        let u = ((x - 429.124) * d - (y - 410.466) * b) / det / 1024. + 0.5;
        let v = ((y - 410.466) * 0.69138 - (x - 429.124) * 0.03868) / det / 1024. + 0.5;
        if (0.0..1.).contains(&u) && (0.0..1.).contains(&v) {
            // The far side of the ring spans several texels per pixel.
            // Average in premultiplied alpha to keep fine strokes golden.
            let tx = (u * ring.width() as f32) as u32;
            let ty = (v * ring.height() as f32) as u32;
            let mut rgb = [0u32; 3];
            let mut alpha = 0;
            for sx in [tx.saturating_sub(1), tx] {
                for sy in [ty.saturating_sub(1), ty] {
                    let color = ring.get_pixel(sx.min(ring.width() - 1), sy.min(ring.height() - 1));
                    let a = u32::from(color[3]);
                    alpha += a;
                    for i in 0..3 {
                        rgb[i] += u32::from(color[i]) * a;
                    }
                }
            }
            if alpha != 0 {
                for i in 0..3 {
                    p[i] = (rgb[i] / alpha) as u8;
                }
                p[3] = (alpha / 4) as u8;
            }
        }
    }
    Some(layer)
}

fn render(vfs: &MiniFs, slots: Slots) -> Option<RgbaImage> {
    let mut layer = project_ring(vfs)?;
    let pointer = fileformats::pal3::cvd::read_cvd(&mut Cursor::new(
        vfs.read_to_end(format!("{DIR}/pointer.cvd")).ok()?,
    ))
    .ok()?;
    let mesh = &pointer.models.iter().find_map(|n| n.model.as_ref())?.mesh;
    let marker = texture(vfs, &format!("{DIR}/01.tga"))?;
    let mut depth = vec![f32::NEG_INFINITY; (WIDTH * HEIGHT) as usize];
    for slot in [0, 4, 1, 5, 2, 3] {
        let [x, y] = FEET[slot];
        let mut draw = Projection {
            image: &mut layer,
            depth: &mut depth,
            x: x - 80.,
            y: y - 64.,
            yaw: (YAW[slot] + 180.).to_radians().sin_cos(),
        };
        if let Some(role) = slots[slot] {
            let base = format!("/basedata/basedata/role/{}", party_battle_model(role)?);
            // Match the field controller’s MV3 scale and V direction.
            let body = fileformats::mv3::read_mv3(&mut Cursor::new(
                vfs.read_to_end(format!("{base}/c01.mv3")).ok()?,
            ))
            .ok()?;
            let name = body.textures.first()?.names.first()?.to_string().ok()?;
            let skin = texture(vfs, &format!("{base}/{name}"))?;
            for model in &body.models {
                let vertices = &model.frames.first()?.vertices;
                for part in &model.meshes {
                    for tri in &part.triangles {
                        let mut points = [Vertex::default(); 3];
                        for (i, p) in points.iter_mut().enumerate() {
                            let pos = vertices.get(tri.indices[i] as usize)?;
                            let uv = model.texcoords.get(tri.texcoord_indices[i] as usize)?;
                            *p = draw.vertex(
                                [pos.x as f32, pos.y as f32, pos.z as f32],
                                (1.96 + (y - 259.) * 0.00235) / 64.,
                                uv.u,
                                -uv.v,
                            );
                        }
                        draw.triangle(points, &skin);
                    }
                }
            }
        } else {
            // The original CVD pointer has a vertical Z axis.
            let vertices = mesh.frames.first()?;
            for mat in &mesh.materials {
                for tri in &mat.triangles {
                    let mut points = [Vertex::default(); 3];
                    for (p, i) in points.iter_mut().zip(tri.indices) {
                        let v = vertices.get(i as usize)?;
                        *p = draw.vertex(
                            [v.position[0], v.position[2] + 6., v.position[1]],
                            1.55,
                            v.tex_coord.u,
                            -v.tex_coord.v,
                        );
                    }
                    draw.triangle(points, &marker);
                }
            }
        }
    }
    Some(layer)
}

#[derive(Clone, Copy, Default)]
struct Vertex {
    x: f32,
    y: f32,
    z: f32,
    u: f32,
    v: f32,
}

struct Projection<'a> {
    image: &'a mut RgbaImage,
    depth: &'a mut [f32],
    x: f32,
    y: f32,
    yaw: (f32, f32),
}

impl Projection<'_> {
    fn vertex(&self, [x, y, z]: [f32; 3], scale: f32, u: f32, v: f32) -> Vertex {
        let (s, c) = self.yaw;
        let z1 = c * z - s * x;
        Vertex {
            x: self.x + scale * (c * x + s * z),
            y: self.y + scale * (0.54 * z1 - 0.868 * y),
            z: self.y + scale * (0.868 * z1 + 0.54 * y),
            u,
            v,
        }
    }

    fn triangle(&mut self, [a, b, c]: [Vertex; 3], skin: &RgbaImage) {
        let edge = |a: Vertex, b: Vertex, x: f32, y: f32| {
            (x - a.x) * (b.y - a.y) - (y - a.y) * (b.x - a.x)
        };
        let area = edge(a, b, c.x, c.y);
        if !area.is_finite() || area.abs() < 1e-5 {
            return;
        }
        let left = a.x.min(b.x).min(c.x).floor() as u32;
        let top = a.y.min(b.y).min(c.y).floor() as u32;
        let right = (a.x.max(b.x).max(c.x).ceil() as u32).min(WIDTH);
        let bottom = (a.y.max(b.y).max(c.y).ceil() as u32).min(HEIGHT);
        for y in top..bottom {
            for x in left..right {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let wa = edge(b, c, px, py) / area;
                let wb = edge(c, a, px, py) / area;
                let wc = 1. - wa - wb;
                if wa < 0. || wb < 0. || wc < 0. {
                    continue;
                }
                let index = (y * WIDTH + x) as usize;
                let z = wa * a.z + wb * b.z + wc * c.z;
                if z <= self.depth[index] {
                    continue;
                }
                let u = (wa * a.u + wb * b.u + wc * c.u).rem_euclid(1.);
                let v = (wa * a.v + wb * b.v + wc * c.v).rem_euclid(1.);
                let color = skin.get_pixel(
                    ((u * skin.width() as f32) as u32).min(skin.width() - 1),
                    ((v * skin.height() as f32) as u32).min(skin.height() - 1),
                );
                if color[3] < 32 {
                    continue;
                }
                self.depth[index] = z;
                self.image.put_pixel(x, y, *color);
            }
        }
    }
}
