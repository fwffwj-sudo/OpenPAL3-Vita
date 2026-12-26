use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};

use imgui::TextureId;

use crate::rendering::{
    BlendMode, ComponentFactory, MaterialDef, RenderObjectHandle, RenderingComponent, ShaderProgram,
    Texture, TextureDef, VertexBuffer, VideoPlayer,
};

use super::{
    material::VitaGLMaterial, render_object::VitaGLRenderObject, shader::{Variant, VitaGLShader},
    texture::VitaGLTexture,
};

pub struct VitaGLComponentFactory {
    shaders: RefCell<HashMap<(ShaderProgram, Variant), Option<Rc<VitaGLShader>>>>,
    textures: RefCell<HashMap<String, Weak<VitaGLTexture>>>,
}

impl ComponentFactory for VitaGLComponentFactory {
    fn supports_alpha_override(&self, material: &MaterialDef) -> bool {
        material.shader() == ShaderProgram::Pal3Actor
    }

    fn create_texture(&self, texture_def: &TextureDef) -> Box<dyn Texture> {
        texture_def.with_image(|img| {
            let rgba_image = img.unwrap_or(&TEXTURE_MISSING_IMAGE);
            Box::new(VitaGLTexture::new(
                rgba_image.width(),
                rgba_image.height(),
                &rgba_image,
            )) as Box<dyn Texture>
        })
    }

    fn create_imgui_texture(
        &self,
        buffer: &[u8],
        row_length: u32,
        width: u32,
        height: u32,
        texture_id: Option<TextureId>,
    ) -> (Box<dyn Texture>, TextureId) {
        let texture = VitaGLTexture::new(width, height, buffer);
        let texture_id = texture.texture_id();
        (Box::new(texture), TextureId::new(texture_id as usize))
    }

    fn remove_imgui_texture(&self, texture_id: Option<TextureId>) {}

    fn create_render_object(
        &self,
        vertices: VertexBuffer,
        indices: Vec<u32>,
        material_def: &MaterialDef,
        host_dynamic: bool,
    ) -> RenderObjectHandle {
        let program = material_def.shader();
        let variant = match (program, material_def.blend()) {
            (ShaderProgram::TexturedNoLight, BlendMode::Additive) => Variant::Additive,
            (ShaderProgram::TexturedLightmap, BlendMode::Opaque) => Variant::OpaqueLightmap,
            _ => Variant::Standard,
        };
        let material = Rc::new(VitaGLMaterial::new(
            material_def,
            self.create_shader(program, variant),
            material_def
                .textures()
                .iter()
                .map(|texture| self.material_texture(texture))
                .collect(),
        ));
        let vro = Rc::new(
            VitaGLRenderObject::new(vertices, indices, material, material_def.params(), host_dynamic)
                .unwrap(),
        );
        RenderObjectHandle::from_vitagl(vro)
    }

    fn create_rendering_component(&self, objects: Vec<RenderObjectHandle>) -> RenderingComponent {
        let mut component = RenderingComponent::new();
        for o in objects {
            component.push_render_object(o);
        }

        component
    }

    fn create_video_player(&self) -> Box<VideoPlayer> {
        Box::new(VideoPlayer::new())
    }

    fn create_render_target(
        &self,
        _width: u32,
        _height: u32,
    ) -> Box<dyn crate::rendering::RenderTarget> {
        // vitagl backend does not yet support offscreen render targets.
        // Tracked in plan.md under todo `vitagl-stub` — once the editor
        // ships on Vita this will need a real FBO-backed implementation.
        unimplemented!("vitagl backend does not yet support offscreen render targets");
    }
}

impl VitaGLComponentFactory {
    pub fn new() -> Self {
        Self {
            shaders: RefCell::new(HashMap::new()),
            textures: RefCell::new(HashMap::new()),
        }
    }

    fn material_texture(&self, def: &TextureDef) -> Rc<VitaGLTexture> {
        let mut cache = self.textures.borrow_mut();
        if let Some(texture) = cache.get(def.cache_key()).and_then(Weak::upgrade) {
            return texture;
        }
        // Share live textures across meshes without keeping retired scenes resident.
        let texture = def.with_image(|image| {
            let image = image.unwrap_or(&TEXTURE_MISSING_IMAGE);
            Rc::new(VitaGLTexture::new(image.width(), image.height(), image))
        });
        cache.insert(def.cache_key().to_owned(), Rc::downgrade(&texture));
        texture
    }

    fn create_shader(&self, shader: ShaderProgram, variant: Variant) -> Option<Rc<VitaGLShader>> {
        self.shaders
            .borrow_mut()
            .entry((shader, variant))
            .or_insert_with(|| match VitaGLShader::new(shader, variant) {
                Err(error) if variant == Variant::OpaqueLightmap => {
                    log::warn!("vita: retrying standard lightmap: {error:#}");
                    VitaGLShader::new(shader, Variant::Standard).ok().map(Rc::new)
                }
                Ok(shader) => Some(Rc::new(shader)),
                Err(error) => {
                    log::warn!("vita: using fixed-function rendering for {shader:?}: {error:#}");
                    None
                }
            })
            .clone()
    }
}

lazy_static::lazy_static! {
    static ref TEXTURE_MISSING_IMAGE: image::RgbaImage
         = image::load_from_memory(radiance_assets::TEXTURE_MISSING_TEXTURE_FILE).unwrap().to_rgba8();
}
