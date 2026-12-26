use anyhow::{Context, bail, ensure};
use vitagl_sys::*;

use crate::{
    math::Mat44,
    rendering::{Shader, ShaderProgram, VertexComponents, shader::ShaderProgramData},
};

// The SDK header has these extensions, but the pinned Rust bindings predate them.
const GL_CG_VERTEX_SHADER_EXT: u32 = 0x890e;
const GL_CG_FRAGMENT_SHADER_EXT: u32 = 0x890f;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Variant {
    Standard,
    Additive,
    OpaqueLightmap,
}

pub struct VitaGLShader {
    name: String,
    vertex_shader: u32,
    fragment_shader: u32,
    program: u32,
    components: VertexComponents,
    clip_rows: [i32; 4],
    world_y_row: i32,
    lightmap_params: i32,
    lightmap_tint: i32,
    uv_xform: i32,
    model_alpha: i32,
}

impl Shader for VitaGLShader {
    fn name(&self) -> &str {
        &self.name
    }
}

impl VitaGLShader {
    pub(super) fn new(shader: ShaderProgram, variant: Variant) -> anyhow::Result<Self> {
        let additive = variant == Variant::Additive;
        let actor = shader == ShaderProgram::Pal3Actor;
        let data = if additive {
            ShaderProgramData::new(
                "TexturedAdditive",
                include_bytes!("shaders/simple_triangle.vert"),
                include_bytes!("shaders/additive_texture.frag"),
                VertexComponents::POSITION | VertexComponents::TEXCOORD,
            )
        } else {
            let mut data = shader_program_data(shader);
            if variant == Variant::OpaqueLightmap {
                data.name = "OpaqueLightmap";
                data.frag_src = include_bytes!("shaders/lightmap_opaque.frag");
            }
            data
        };
        log::info!("vita: compiling Cg shader {}", data.name);
        let mut shader = Self {
            name: data.name.to_owned(),
            vertex_shader: 0,
            fragment_shader: 0,
            program: 0,
            components: data.components,
            clip_rows: [-1; 4],
            world_y_row: -1,
            lightmap_params: -1,
            lightmap_tint: -1,
            uv_xform: -1,
            model_alpha: -1,
        };
        let two_textures = data.components.contains(VertexComponents::TEXCOORD2);
        shader.vertex_shader = compile_cg(GL_CG_VERTEX_SHADER_EXT, data.vert_src)
            .with_context(|| format!("{} vertex shader", data.name))?;
        shader.fragment_shader = compile_cg(GL_CG_FRAGMENT_SHADER_EXT, data.frag_src)
            .with_context(|| format!("{} fragment shader", data.name))?;

        unsafe {
            let program = glCreateProgram();
            ensure!(program != 0, "cannot create {} shader program", data.name);
            shader.program = program;
            glAttachShader(program, shader.vertex_shader);
            glAttachShader(program, shader.fragment_shader);
            glBindAttribLocation(program, 0, c"position".as_ptr());
            if data.components.contains(VertexComponents::TEXCOORD) {
                glBindAttribLocation(program, 1, c"texcoord".as_ptr());
            }
            if two_textures {
                glBindAttribLocation(program, 2, c"texcoord2".as_ptr());
            }
            glLinkProgram(program);
            let mut linked = 0;
            glGetProgramiv(program, GL_LINK_STATUS, &mut linked);
            ensure!(linked == GL_TRUE as i32, "cannot link {} shader program", data.name);

            let mut previous = 0;
            glGetIntegerv(GL_CURRENT_PROGRAM, &mut previous);
            glUseProgram(program);
            glUniform1i(glGetUniformLocation(program, c"texSampler".as_ptr()), 0);
            if two_textures {
                glUniform1i(glGetUniformLocation(program, c"texSampler2".as_ptr()), 1);
            }
            glUseProgram(previous as u32);

            shader.clip_rows = [c"clipRow0", c"clipRow1", c"clipRow2", c"clipRow3"]
                .map(|name| glGetUniformLocation(program, name.as_ptr()));
            ensure!(
                shader.clip_rows.iter().all(|location| *location != -1 && *location != 0),
                "{} is missing clip transform uniforms: {:?}",
                data.name,
                shader.clip_rows,
            );
            shader.world_y_row = glGetUniformLocation(program, c"worldYRow".as_ptr());
            if additive {
                shader.uv_xform = glGetUniformLocation(program, c"uvXform".as_ptr());
                ensure!(
                    shader.uv_xform != -1 && shader.uv_xform != 0,
                    "{} is missing the atlas UV uniform",
                    data.name,
                );
            }
            if actor {
                shader.model_alpha = glGetUniformLocation(program, c"modelAlpha".as_ptr());
                ensure!(
                    shader.model_alpha != -1 && shader.model_alpha != 0,
                    "{} is missing its model alpha uniform",
                    data.name,
                );
            }
            if shader.components.contains(VertexComponents::TEXCOORD2) {
                shader.lightmap_params = glGetUniformLocation(program, c"lightmapParams".as_ptr());
                shader.lightmap_tint = glGetUniformLocation(program, c"lightmapTint".as_ptr());
                ensure!(
                    [shader.lightmap_params, shader.lightmap_tint]
                        .iter()
                        .all(|location| *location != -1 && *location != 0),
                    "{} is missing lightmap uniforms",
                    data.name,
                );
            }
        }
        log::info!("vita: linked Cg shader {}", data.name);
        Ok(shader)
    }

    pub fn program(&self) -> u32 {
        self.program
    }

    pub fn components(&self) -> VertexComponents {
        self.components
    }

    pub fn set_lightmap_uniforms(&self, params: &[f32; 4], tint: &[f32; 4]) {
        unsafe {
            glUniform4fv(self.lightmap_params, 1, params.as_ptr());
            glUniform4fv(self.lightmap_tint, 1, tint.as_ptr());
        }
    }

    pub fn set_uv_xform(&self, transform: &[f32; 4]) {
        if self.uv_xform != -1 {
            unsafe { glUniform4fv(self.uv_xform, 1, transform.as_ptr()) };
        }
    }

    pub fn set_model_alpha(&self, alpha: f32) {
        if self.model_alpha != -1 {
            unsafe { glUniform1f(self.model_alpha, alpha) };
        }
    }

    pub fn set_transform(&self, view_projection: &Mat44, model: &Mat44) {
        // Send explicit row vectors so native Cg and OpenGL matrix layouts
        // cannot change the order of the clip-space coordinates.
        let clip = Mat44::multiplied(view_projection, model);
        unsafe {
            for (location, row) in self.clip_rows.iter().zip(clip.floats()) {
                glUniform4fv(*location, 1, row.as_ptr());
            }
            if self.world_y_row != -1 && self.world_y_row != 0 {
                glUniform4fv(self.world_y_row, 1, model.floats()[1].as_ptr());
            }
        }
    }
}

impl Drop for VitaGLShader {
    fn drop(&mut self) {
        unsafe {
            if self.program != 0 {
                glDeleteProgram(self.program);
            }
            if self.vertex_shader != 0 {
                glDeleteShader(self.vertex_shader);
            }
            if self.fragment_shader != 0 {
                glDeleteShader(self.fragment_shader);
            }
        }
    }
}

fn shader_program_data(shader: ShaderProgram) -> ShaderProgramData {
    match shader {
        ShaderProgram::TexturedNoLight => ShaderProgramData::new(
            "TexturedNoLight",
            include_bytes!("shaders/simple_triangle.vert"),
            include_bytes!("shaders/simple_triangle.frag"),
            VertexComponents::POSITION | VertexComponents::TEXCOORD,
        ),
        ShaderProgram::TexturedLightmap => ShaderProgramData::new(
            "TexturedLightmap",
            include_bytes!("shaders/lightmap_texture.vert"),
            include_bytes!("shaders/lightmap_texture.frag"),
            VertexComponents::POSITION | VertexComponents::TEXCOORD | VertexComponents::TEXCOORD2,
        ),
        ShaderProgram::GradientY => ShaderProgramData::new(
            "GradientY",
            include_bytes!("shaders/gradient_y.vert"),
            include_bytes!("shaders/gradient_y.frag"),
            VertexComponents::POSITION,
        ),
        // The Vita backend has no per-pixel lit shader yet; fall back to the
        // unlit textured program. The vertex layout still declares NORMAL so
        // the buffer stride matches what the actor loader produces (the
        // fallback shader simply ignores the normal attribute).
        ShaderProgram::TexturedDynamicLit => ShaderProgramData::new(
            "TexturedDynamicLit",
            include_bytes!("shaders/simple_triangle.vert"),
            include_bytes!("shaders/simple_triangle.frag"),
            VertexComponents::POSITION | VertexComponents::NORMAL | VertexComponents::TEXCOORD,
        ),
        // The Vita backend has no terrain-splat shader; fall back to the
        // unlit textured program (samples only the first bound texture). The
        // vertex layout keeps NORMAL | TEXCOORD so the buffer stride matches
        // what the terrain builder produces.
        ShaderProgram::TerrainSplat => ShaderProgramData::new(
            "TerrainSplat",
            include_bytes!("shaders/simple_triangle.vert"),
            include_bytes!("shaders/simple_triangle.frag"),
            VertexComponents::POSITION | VertexComponents::NORMAL | VertexComponents::TEXCOORD,
        ),
        // PSVita has no wind animation; fall back to the plain textured shader.
        ShaderProgram::GrassWind => ShaderProgramData::new(
            "GrassWind",
            include_bytes!("shaders/simple_triangle.vert"),
            include_bytes!("shaders/simple_triangle.frag"),
            VertexComponents::POSITION | VertexComponents::TEXCOORD,
        ),
        // PSVita has no per-pixel lit PAL3 actor shader; fall back to plain
        // textured (declares NORMAL so the actor buffer stride matches).
        ShaderProgram::Pal3Actor => ShaderProgramData::new(
            "Pal3Actor",
            include_bytes!("shaders/simple_triangle.vert"),
            include_bytes!("shaders/actor_texture.frag"),
            VertexComponents::POSITION | VertexComponents::TEXCOORD,
        ),
        ShaderProgram::Pal3Geom => ShaderProgramData::new(
            "Pal3Geom",
            include_bytes!("shaders/simple_triangle.vert"),
            include_bytes!("shaders/simple_triangle.frag"),
            VertexComponents::POSITION | VertexComponents::NORMAL | VertexComponents::TEXCOORD,
        ),
        ShaderProgram::Pal3Prop => ShaderProgramData::new(
            "Pal3Prop",
            include_bytes!("shaders/simple_triangle.vert"),
            include_bytes!("shaders/simple_triangle.frag"),
            VertexComponents::POSITION | VertexComponents::NORMAL | VertexComponents::TEXCOORD,
        ),
    }
}

fn compile_cg(kind: u32, source: &[u8]) -> anyhow::Result<u32> {
    unsafe {
        let shader = glCreateShader(kind);
        ensure!(shader != 0, "cannot create shader");
        glShaderSource(shader, 1, &source.as_ptr().cast(), &(source.len() as i32));
        glCompileShader(shader);
        let mut compiled = 0;
        glGetShaderiv(shader, GL_COMPILE_STATUS, &mut compiled);
        if compiled == GL_TRUE as i32 {
            return Ok(shader);
        }

        let error = glGetError();
        let mut capacity = 0;
        let mut written = 0;
        glGetShaderiv(shader, GL_INFO_LOG_LENGTH, &mut capacity);
        let mut log = vec![0; capacity.max(0) as usize];
        if capacity > 0 {
            glGetShaderInfoLog(shader, capacity, &mut written, log.as_mut_ptr().cast());
        }
        glDeleteShader(shader);
        log.truncate(written.max(0) as usize);
        bail!("Cg compilation failed (GL error {error:#06x}) {}", String::from_utf8_lossy(&log));
    }
}
