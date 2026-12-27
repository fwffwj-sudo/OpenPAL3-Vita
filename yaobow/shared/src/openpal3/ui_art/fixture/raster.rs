//! Test-only scene rasterizer shared by battle and field previews.
use image::RgbaImage;
use radiance::{
    components::mesh::Geometry,
    math::Mat44,
    rendering::{BlendMode, CullMode, ShaderProgram},
};

#[derive(Clone, Copy)]
struct Vertex {
    x: f32,
    y: f32,
    q: f32,
    u: f32,
    v: f32,
    lu: f32,
    lv: f32,
}

pub(crate) fn raster(
    g: &Geometry,
    matrix: &Mat44,
    dst: &mut RgbaImage,
    depth: &mut [f32],
    near: f32,
) {
    render::<false>(g, matrix, dst, depth, near)
}

// Approximate VitaGL's GL_LINEAR filtering and lightmap fragment shader.
// Keep point sampling for existing field and battle reference captures.
pub(crate) fn raster_vita(
    g: &Geometry,
    matrix: &Mat44,
    dst: &mut RgbaImage,
    depth: &mut [f32],
    near: f32,
) {
    render::<true>(g, matrix, dst, depth, near)
}

fn filtered(image: &RgbaImage, u: f32, v: f32) -> image::Rgba<u8> {
    let axis = |value: f32, size: u32| {
        let t = value.rem_euclid(1.) * size as f32 - 0.5;
        let i = (t.floor() as i32).rem_euclid(size as i32) as u32;
        (i, (i + 1) % size, t - t.floor())
    };
    let (x, xx, fx) = axis(u, image.width());
    let (y, yy, fy) = axis(v, image.height());
    let lerp = |a, b, f: f32| a + (b - a) * f;
    image::Rgba(std::array::from_fn(|i| {
        let row = |y| lerp(image[(x, y)][i] as f32, image[(xx, y)][i] as f32, fx);
        lerp(row(y), row(yy), fy).round() as u8
    }))
}

fn render<const VITA: bool>(
    g: &Geometry,
    matrix: &Mat44,
    dst: &mut RgbaImage,
    depth: &mut [f32],
    near: f32,
) {
    let cull = g.material.shader() == ShaderProgram::TexturedLightmap
        && g.material.cull() == CullMode::Back;
    let (w, h) = dst.dimensions();
    let textures = g.material.textures();
    let light = if textures.len() == 2 {
        textures[0].with_image(|image| image.cloned())
    } else {
        None
    };
    let Some(tex) = textures.last() else {
        return;
    };
    let vertices: Vec<_> = (0..g.vertices.count())
        .map(|i| {
            let p = g.vertices.position(i)?;
            let t = g.vertices.tex_coord(i)?;
            let [x, y, _, z] = matrix
                .floats()
                .map(|row| row[0] * p.x + row[1] * p.y + row[2] * p.z + row[3]);
            if z <= 1. {
                return None;
            }
            let q = 1. / z;
            Some(Vertex {
                x: (1. + x * q) * 0.5 * w as f32,
                y: (1. - y * q) * 0.5 * h as f32,
                q,
                u: t.x * q,
                v: t.y * q,
                lu: g.vertices.tex_coord2(i).map_or(0., |t| t.x * q),
                lv: g.vertices.tex_coord2(i).map_or(0., |t| t.y * q),
            })
        })
        .collect();
    tex.with_image(|img| {
        let Some(img) = img else { return };
        for tri in g.indices.chunks_exact(3) {
            let [Some(a), Some(b), Some(c)] =
                [tri[0], tri[1], tri[2]].map(|i| vertices[i as usize])
            else {
                continue;
            };
            let edge = |a: Vertex, b: Vertex, x: f32, y: f32| {
                (x - a.x) * (b.y - a.y) - (y - a.y) * (b.x - a.x)
            };
            let area = edge(a, b, c.x, c.y);
            if area.abs() < 1e-5 || (cull && area < 0.) {
                continue;
            }
            let minx = a.x.min(b.x).min(c.x).floor() as u32;
            let maxx = (a.x.max(b.x).max(c.x).ceil() as u32).min(w);
            let miny = a.y.min(b.y).min(c.y).floor() as u32;
            let maxy = (a.y.max(b.y).max(c.y).ceil() as u32).min(h);
            for y in miny..maxy {
                for x in minx..maxx {
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let l = edge(b, c, px, py) / area;
                    let m = edge(c, a, px, py) / area;
                    let n = 1. - l - m;
                    if l < 0. || m < 0. || n < 0. {
                        continue;
                    }
                    let q = l * a.q + m * b.q + n * c.q;
                    let d = &mut depth[(y * w + x) as usize];
                    if q < *d || q * near > 1. {
                        continue;
                    }
                    let sample = |tex: &RgbaImage, u: f32, v: f32| {
                        if VITA {
                            filtered(tex, u / q, v / q)
                        } else {
                            let axis = |v: f32, size: u32| {
                                (((v / q).rem_euclid(1.) * size as f32) as u32).min(size - 1)
                            };
                            tex[(axis(u, tex.width()), axis(v, tex.height()))]
                        }
                    };
                    let mut color = sample(img, l * a.u + m * b.u + n * c.u, l * a.v + m * b.v + n * c.v);
                    if let Some(light) = &light {
                        let lamp = sample(light, l * a.lu + m * b.lu + n * c.lu, l * a.lv + m * b.lv + n * c.lv);
                        for i in 0..3 {
                            let params = g.material.params();
                            let base = f32::from(color[i]);
                            let light = f32::from(lamp[i]);
                            color[i] = if VITA {
                                let baked = light * 1.5 * params.intensity / 255. + params.ambient_floor;
                                let mid = baked.clamp(0., 1.);
                                base * (baked + mid * (1. - mid) * 0.42)
                            } else {
                                base * light * 1.5 * params.intensity / 255.
                            } as u8;
                        }
                    }
                    if g.material.blend() == BlendMode::Additive {
                        let pixel = dst.get_pixel_mut(x, y);
                        for i in 0..3 {
                            pixel[i] = pixel[i].saturating_add(
                                (u16::from(color[i]) * u16::from(color[3]) / 255) as u8,
                            );
                        }
                    } else if VITA && g.material.blend() == BlendMode::AlphaBlend && light.is_some() {
                        // The lightmap shader samples premultiplied diffuse
                        // textures. Preserve the sky behind the moon's halo.
                        let pixel = dst.get_pixel_mut(x, y);
                        for i in 0..3 {
                            let background = u16::from(pixel[i]) * u16::from(255 - color[3]);
                            pixel[i] = color[i].saturating_add((background / 255) as u8);
                        }
                    } else if g.material.blend() == BlendMode::Multiply {
                        let pixel = dst.get_pixel_mut(x, y);
                        for i in 0..3 {
                            pixel[i] = (u16::from(pixel[i]) * u16::from(color[i]) / 255) as u8;
                        }
                    } else if color[3] > 96 {
                        dst.put_pixel(x, y, color);
                        *d = q;
                    }
                }
            }
        }
    })
}
