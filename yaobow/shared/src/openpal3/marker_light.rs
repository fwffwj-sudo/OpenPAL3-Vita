//! Ground markers share the field camera and depth buffer. Emitted light
//! adds to the terrain colour without writing over the terrain's depth.
use super::asset_manager::AssetManager;
use common::store_ext::StoreExt2;
use radiance::{
    components::mesh::{Geometry, TexCoord},
    math::Vec3,
    rendering::{BlendMode, CullMode, SimpleMaterialDef},
};

pub(super) fn effect_image(assets: &AssetManager, name: &str) -> Option<image::RgbaImage> {
    let bytes = assets
        .vfs()
        .read_to_end(format!("/basedata/basedata/effect/{name}.dds"))
        .ok()?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Dds).ok()?;
    Some(image.into_rgba8())
}

pub(super) fn light_mesh(name: &str, image: image::RgbaImage, quads: &[[[f32; 3]; 4]]) -> Geometry {
    let mut vertices = Vec::new();
    let mut uv = Vec::new();
    let mut indices = Vec::new();
    for quad in quads {
        let base = vertices.len() as u32;
        vertices.extend(quad.iter().map(|&[x, y, z]| Vec3::new(x, y, z)));
        uv.extend([[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(|[u, v]| TexCoord::new(u, v)));
        indices.extend([0, 2, 1, 0, 3, 2].map(|i| base + i));
    }
    let material = SimpleMaterialDef::create_with_image(name, Some(image))
        .with_blend(BlendMode::Additive)
        .with_cull(CullMode::None);
    Geometry::new(&vertices, None, &[uv], indices, material)
}
