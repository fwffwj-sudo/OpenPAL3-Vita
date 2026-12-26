use std::rc::Rc;

use crate::rendering::{BlendMode, CullMode, MaterialDef, ShaderProgram};

use super::{shader::VitaGLShader, texture::VitaGLTexture};

pub struct VitaGLMaterial {
    name: String,
    shader: Option<Rc<VitaGLShader>>,
    program: ShaderProgram,
    blend: BlendMode,
    cull_lightmap_backfaces: bool,
    lightmap_params: [f32; 4],
    lightmap_tint: [f32; 4],
    textures: Vec<Rc<VitaGLTexture>>,
}

impl std::fmt::Debug for VitaGLMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_fmt(format_args!("VitaGLMaterial"))
    }
}

impl VitaGLMaterial {
    pub fn new(
        def: &MaterialDef,
        shader: Option<Rc<VitaGLShader>>,
        textures: Vec<Rc<VitaGLTexture>>,
    ) -> Self {
        let alpha_test = def.blend() == BlendMode::AlphaTest;
        let params = def.params();
        Self {
            name: def.debug_name().to_string(),
            shader,
            program: def.shader(),
            blend: def.blend(),
            cull_lightmap_backfaces: def.shader() == ShaderProgram::TexturedLightmap
                && def.cull() == CullMode::Back,
            lightmap_params: [
                if alpha_test { params.alpha_ref } else { -1. },
                1.5 * params.intensity,
                params.ambient_floor,
                if def.blend() == BlendMode::Opaque { 1. } else { 0. },
            ],
            lightmap_tint: params.tint,
            textures,
        }
    }

    pub fn uses_multiply(&self) -> bool {
        self.blend == BlendMode::Multiply
    }

    pub fn uses_additive(&self) -> bool {
        self.blend == BlendMode::Additive
    }

    pub fn supports_alpha_override(&self) -> bool {
        self.program == ShaderProgram::Pal3Actor && self.shader.is_some()
    }

    pub(super) fn opaque_output(&self, model_alpha: f32) -> bool {
        self.shader.is_some() && model_alpha == 1. && (
            (self.uses_lightmap() && self.blend == BlendMode::Opaque)
            || (self.program == ShaderProgram::Pal3Actor && self.blend == BlendMode::AlphaTest)
        )
    }

    pub fn uses_lightmap(&self) -> bool {
        self.program == ShaderProgram::TexturedLightmap
    }

    pub fn culls_backfaces(&self) -> bool {
        self.cull_lightmap_backfaces || self.uses_additive()
    }

    pub fn shader(&self) -> Option<&VitaGLShader> {
        self.shader.as_deref()
    }

    pub fn set_lightmap_uniforms(&self, shader: &VitaGLShader) {
        if self.uses_lightmap() {
            shader.set_lightmap_uniforms(&self.lightmap_params, &self.lightmap_tint);
        }
    }

    pub fn fallback_texture_slot(&self) -> usize {
        // Lightmapped materials store the lightmap in slot zero and the base texture in slot one.
        usize::from(self.program == ShaderProgram::TexturedLightmap && self.textures.len() > 1)
    }

    pub fn textures(&self) -> &[Rc<VitaGLTexture>] {
        &self.textures
    }
}
