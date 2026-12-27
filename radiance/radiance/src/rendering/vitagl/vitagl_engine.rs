use std::{rc::Rc, time::{Duration, Instant}};

use crosscom::ComRc;
use imgui_rs_vitagl_renderer::ImguiRenderer;
use vitagl_sys::*;

use crate::{
    comdef::{IEntityExt, IScene, ISceneExt},
    components::mesh::animated_mesh::frame_poses::FramePoses,
    imgui::ImguiFrame,
    math::{Mat44, aabb_visible},
    rendering::{ComponentFactory, RenderObject, RenderingEngine, VertexComponents},
    scene::{Frustum, Viewport},
};

use super::{factory::VitaGLComponentFactory, imgui, render_object::VitaGLRenderObject};

#[derive(Default)]
struct RenderSample {
    frames: u32,
    scene_us: u64,
    ui_us: u64,
    swap_us: u64,
    scene_draws: usize,
    ui_draws: usize,
    worst_us: u64,
    pose_uploads: usize,
    pose_hits: usize,
}

pub struct VitaGLRenderingEngine {
    sample: RenderSample,
    factory: Rc<VitaGLComponentFactory>,
    imgui: ImguiRenderer,
    reported_ui_draw: bool,
    reported_scene_draw: bool,
    large_scene_sample: Option<(Instant, u32)>,
}

impl VitaGLRenderingEngine {
    pub fn new() -> Self {
        unsafe {
            vglInit(0x800000);
            vglWaitVblankStart(GL_TRUE as u8);
            glClearColor(0., 0., 0., 0.);
            glViewport(0, 0, 960, 544);

            glMatrixMode(GL_PROJECTION);
            glLoadIdentity();
            gluPerspective(90., 960. / 544., 0.01, 100.);
        }

        Self {
            factory: Rc::new(VitaGLComponentFactory::new()),
            imgui: ImguiRenderer::new(),
            sample: RenderSample::default(),
            reported_ui_draw: false,
            reported_scene_draw: false,
            large_scene_sample: None,
        }
    }
}

impl RenderingEngine for VitaGLRenderingEngine {
    fn render(&mut self, scene: Option<ComRc<IScene>>, viewport: Viewport, ui_frame: ImguiFrame) {
        let start = Instant::now();
        unsafe {
            glDepthMask(GL_TRUE as u8);
            glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
            glEnable(GL_DEPTH_TEST);
            glDepthFunc(GL_LESS);
        }

        let mut scene_draws = 0;
        let mut scene_objects = 0;
        if let Some(scene) = scene.filter(|scene| scene.visible()) {
            let (view, proj) = {
                let camera = scene.camera();
                let view = Mat44::inversed(camera.transform().matrix());
                let proj = *camera.projection_matrix();
                (view, proj)
            };
            let view_projection = Mat44::multiplied(&proj, &view);

            let mut r_objects = Vec::new();
            for entity in scene.visible_entities() {
                let Some(component) = entity.get_rendering_component() else { continue; };
                let world = entity.world_transform();
                let model = world.matrix();
                let objects = component.vitagl_render_objects();
                scene_objects += objects.len();
                let mut frustum = None;
                for object in objects {
                    if let Some((min, max)) = object.local_aabb() {
                        let frustum = frustum.get_or_insert_with(|| Frustum::from_view_projection(
                            &Mat44::multiplied(&view_projection, model),
                        ));
                        if !aabb_visible(min, max, frustum) {
                            continue;
                        }
                    }
                    object.set_model_matrix(model.clone());
                    r_objects.push(object.clone());
                }
            }

            // Draw shadows over geometry, then apply the light from flames and glows.
            r_objects.sort_by_key(|obj| {
                let material = obj.material();
                (material.uses_additive(), material.uses_multiply(), obj.model_alpha() < 1.)
            });
            let mut multiply = false;
            let mut additive = false;
            let mut fading = false;
            let mut cull_backfaces = false;
            let mut premultiplied = false;
            let mut blending = true;
            let mut program = None;
            let mut bound_textures = [None; 2];
            unsafe {
                glEnable(GL_BLEND);
                glBlendEquation(GL_FUNC_ADD);
                glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
                glDisable(GL_CULL_FACE);
                glCullFace(GL_BACK);
                glFrontFace(GL_CCW);
            }
            // Keep the VBO owners alive until every borrower has drawn.
            let mut poses = FramePoses::default();
            for obj in &r_objects {
                let material = obj.material();
                let model_alpha = obj.model_alpha();
                if model_alpha == 0. {
                    continue;
                }
                let vertex_buffer = obj.visible_vertex_buffer(&mut poses);
                let needs_blend = !material.opaque_output(model_alpha);
                if blending != needs_blend {
                    unsafe {
                        if needs_blend { glEnable(GL_BLEND) } else { glDisable(GL_BLEND) }
                    }
                    blending = needs_blend;
                }
                if cull_backfaces != material.culls_backfaces() {
                    cull_backfaces = material.culls_backfaces();
                    unsafe {
                        if cull_backfaces {
                            glEnable(GL_CULL_FACE);
                        } else {
                            glDisable(GL_CULL_FACE);
                        }
                    }
                }
                if !additive && material.uses_additive() {
                    additive = true;
                    unsafe {
                        glBlendFuncSeparate(GL_ONE, GL_ONE, GL_ZERO, GL_ONE);
                        glDepthMask(GL_FALSE as u8);
                    }
                } else if !multiply && material.uses_multiply() {
                    multiply = true;
                    unsafe {
                        glBlendFuncSeparate(GL_DST_COLOR, GL_ZERO, GL_ZERO, GL_ONE);
                        glDepthMask(GL_FALSE as u8);
                    }
                } else if !fading && model_alpha < 1. {
                    fading = true;
                    unsafe { glDepthMask(GL_FALSE as u8) };
                }
                if blending && !multiply && !additive && premultiplied != material.uses_lightmap() {
                    premultiplied = material.uses_lightmap();
                    let source = if premultiplied { GL_ONE } else { GL_SRC_ALPHA };
                    unsafe { glBlendFunc(source, GL_ONE_MINUS_SRC_ALPHA) };
                }
                let Some(shader) = material.shader() else {
                    draw_fixed_function(obj, vertex_buffer, &view, &proj);
                    program = None;
                    bound_textures = [None; 2];
                    scene_draws += 1;
                    continue;
                };
                unsafe {
                    if program != Some(shader.program()) {
                        glUseProgram(shader.program());
                        program = Some(shader.program());
                    }

                    let textures = material.textures();
                    let uses_uv = shader.components().contains(VertexComponents::TEXCOORD);
                    let uses_uv2 = shader.components().contains(VertexComponents::TEXCOORD2);
                    for (unit, texture) in textures.iter().take(if uses_uv2 { 2 } else { 1 }).enumerate() {
                        let id = texture.texture_id();
                        if bound_textures[unit] != Some(id) {
                            glActiveTexture(if unit == 0 { GL_TEXTURE0 } else { GL_TEXTURE1 });
                            glBindTexture(GL_TEXTURE_2D, id);
                            bound_textures[unit] = Some(id);
                        }
                    }

                    {
                        shader.set_transform(&view_projection, &obj.model_matrix());
                        material.set_lightmap_uniforms(shader);
                        shader.set_model_alpha(model_alpha);
                        if additive {
                            shader.set_uv_xform(&obj.uv_xform());
                        }

                        glEnableVertexAttribArray(0);
                        glBindBuffer(GL_ARRAY_BUFFER, vertex_buffer);
                        glVertexAttribPointer(
                            0,
                            3,
                            GL_FLOAT,
                            GL_FALSE as u8,
                            obj.stride(),
                            obj.vertex_offset() as *const _,
                        );

                        if uses_uv {
                            glEnableVertexAttribArray(1);
                            glVertexAttribPointer(
                                1,
                                2,
                                GL_FLOAT,
                                GL_FALSE as u8,
                                obj.stride(),
                                obj.tex_coord_offset() as *const _,
                            );
                        } else {
                            glDisableVertexAttribArray(1);
                        }

                        if uses_uv2 {
                            glEnableVertexAttribArray(2);
                            glVertexAttribPointer(
                                2,
                                2,
                                GL_FLOAT,
                                GL_FALSE as u8,
                                obj.stride(),
                                obj.tex_coord2_offset() as *const _,
                            );
                        } else {
                            glDisableVertexAttribArray(2);
                        }

                        glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, obj.index_buffer());
                        glDrawElements(
                            GL_TRIANGLES,
                            obj.index_count(),
                            obj.index_type(),
                            std::ptr::null(),
                        );
                        scene_draws += 1;
                    }
                }
            }
            self.sample.pose_hits += poses.hits;
            self.sample.pose_uploads += poses.uploads;
            unsafe {
                if !blending { glEnable(GL_BLEND); }
                if multiply || additive || fading {
                    glDepthMask(GL_TRUE as u8);
                }
                if multiply || additive || premultiplied {
                    glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
                }
                if cull_backfaces {
                    glDisable(GL_CULL_FACE);
                }
            }
        }

        let first_scene_draw = !self.reported_scene_draw && scene_draws > 0;
        if first_scene_draw {
            let error = unsafe { glGetError() };
            log::info!("vita: submitted first 3D frame: {scene_draws} draws, GL error {error:#06x}");
        }
        let ui_start = Instant::now();
        let ui_draws = imgui::render(!self.reported_ui_draw);
        let first_ui_draw = ui_draws > 0 && !self.reported_ui_draw;
        let swap_start = Instant::now();
        unsafe {
            vglSwapBuffers(GL_FALSE as u8);
        }
        let end = Instant::now();
        let sample = &mut self.sample;
        sample.frames += 1;
        sample.scene_draws += scene_draws;
        sample.ui_draws += ui_draws;
        sample.scene_us += (ui_start - start).as_micros() as u64;
        sample.ui_us += (swap_start - ui_start).as_micros() as u64;
        sample.swap_us += (end - swap_start).as_micros() as u64;
        sample.worst_us = sample.worst_us.max((end - start).as_micros() as u64);
        if sample.frames == 120 {
            // CPU wall times. Swap can include queued GPU work or a vblank.
            log::info!(
                "vita: render 120 avg us scene={} ui={} swap={} peak={} draws={}/{} pose_uploads={} pose_reuse={}",
                sample.scene_us / 120, sample.ui_us / 120, sample.swap_us / 120, sample.worst_us,
                sample.scene_draws / 120, sample.ui_draws / 120, sample.pose_uploads, sample.pose_hits,
            );
            *sample = RenderSample::default();
        }
        if scene_objects >= 600 {
            let (start, frames) = self.large_scene_sample.get_or_insert_with(|| (Instant::now(), 0));
            *frames += 1;
            let elapsed = start.elapsed();
            if elapsed >= Duration::from_secs(5) {
                log::info!("vita: large scene {:.1} fps, {scene_draws}/{scene_objects} 3D draws", *frames as f32 / elapsed.as_secs_f32());
                self.large_scene_sample = None;
            }
        } else {
            self.large_scene_sample = None;
        }
        if first_ui_draw {
            self.reported_ui_draw = true;
            log::info!("vita: presented first UI frame");
        }
        if first_scene_draw {
            self.reported_scene_draw = true;
            log::info!("vita: presented first 3D frame");
        }
    }

    fn view_extent(&self) -> (u32, u32) {
        (960, 544)
    }

    fn component_factory(&self) -> Rc<dyn ComponentFactory> {
        self.factory.clone()
    }

    fn begin_frame(&mut self) {
        self.imgui.new_frame();
    }

    fn end_frame(&mut self) {}

    fn render_scene_to_target(
        &mut self,
        _scene: ComRc<IScene>,
        _target: &mut dyn crate::rendering::RenderTarget,
    ) {
        unimplemented!("vitagl backend does not yet support offscreen render targets");
    }
}

impl Drop for VitaGLRenderingEngine {
    fn drop(&mut self) {}
}

fn draw_fixed_function(obj: &VitaGLRenderObject, vertex_buffer: u32, view: &Mat44, projection: &Mat44) {
    let material = obj.material();
    let slot = material.fallback_texture_slot();
    let texcoord = obj.tex_coord_offset();
    let model_view = Mat44::multiplied(view, &obj.model_matrix());
    unsafe {
        glUseProgram(0);
        glMatrixMode(GL_PROJECTION);
        glLoadTransposeMatrixf(projection.floats().as_ptr().cast());
        glMatrixMode(GL_MODELVIEW);
        glLoadTransposeMatrixf(model_view.floats().as_ptr().cast());
        glActiveTexture(GL_TEXTURE1);
        glDisable(GL_TEXTURE_2D);
        glActiveTexture(GL_TEXTURE0);
        glClientActiveTexture(GL_TEXTURE0);
        glEnable(GL_TEXTURE_2D);
        glBindTexture(
            GL_TEXTURE_2D,
            material.textures().get(slot).map_or(0, |t| t.texture_id()),
        );
        glTexEnvi(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, GL_MODULATE as i32);
        glColor4f(1., 1., 1., 1.);
        if !material.uses_additive() {
            glEnable(GL_ALPHA_TEST);
            glAlphaFunc(GL_GEQUAL, 0.4);
        }

        glBindBuffer(GL_ARRAY_BUFFER, vertex_buffer);
        glEnableClientState(GL_VERTEX_ARRAY);
        glEnableClientState(GL_TEXTURE_COORD_ARRAY);
        glVertexPointer(3, GL_FLOAT, obj.stride(), obj.vertex_offset() as *const _);
        glTexCoordPointer(2, GL_FLOAT, obj.stride(), texcoord as *const _);
        glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, obj.index_buffer());
        glDrawElements(GL_TRIANGLES, obj.index_count(), obj.index_type(), std::ptr::null());
        glDisableClientState(GL_TEXTURE_COORD_ARRAY);
        glDisableClientState(GL_VERTEX_ARRAY);
        glDisable(GL_ALPHA_TEST);
    }
}
