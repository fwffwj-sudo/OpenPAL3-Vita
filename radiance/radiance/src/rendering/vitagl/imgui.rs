use std::mem::{offset_of, size_of};

use imgui::internal::{RawCast, RawWrapper};
use imgui::{DrawCmd, DrawData, DrawVert, sys};
use vitagl_sys::*;

pub(super) fn render(report: bool) -> usize {
    unsafe { sys::igRender() };
    let Some(raw) = (unsafe { sys::igGetDrawData().as_ref() }) else {
        return 0;
    };
    let data = unsafe { DrawData::from_raw(raw) };
    let [scale_x, scale_y] = data.framebuffer_scale;
    let [display_x, display_y] = data.display_pos;
    let [width, height] = data.display_size;
    let fb_width = (width * scale_x) as i32;
    let fb_height = (height * scale_y) as i32;
    if fb_width <= 0 || fb_height <= 0 || data.draw_lists_count() == 0 {
        return 0;
    }

    if report {
        // Discard errors from earlier work before measuring the UI pass.
        unsafe { glGetError() };
    }
    unsafe {
        glMatrixMode(GL_PROJECTION);
        glPushMatrix();
        glMatrixMode(GL_MODELVIEW);
        glPushMatrix();
    }
    let set_state = || unsafe {
        glUseProgram(0);
        glBindBuffer(GL_ARRAY_BUFFER, 0);
        glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, 0);
        glActiveTexture(GL_TEXTURE1);
        glDisable(GL_TEXTURE_2D);
        glActiveTexture(GL_TEXTURE0);
        glClientActiveTexture(GL_TEXTURE0);
        glEnable(GL_TEXTURE_2D);
        glTexEnvi(GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, GL_MODULATE as i32);
        glEnable(GL_BLEND);
        glBlendEquation(GL_FUNC_ADD);
        glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
        glDisable(GL_CULL_FACE);
        glDisable(GL_DEPTH_TEST);
        glEnable(GL_SCISSOR_TEST);
        glEnableClientState(GL_VERTEX_ARRAY);
        glEnableClientState(GL_TEXTURE_COORD_ARRAY);
        glEnableClientState(GL_COLOR_ARRAY);
        glViewport(0, 0, fb_width, fb_height);
        glMatrixMode(GL_PROJECTION);
        glLoadIdentity();
        glOrthof(
            display_x,
            display_x + width,
            display_y + height,
            display_y,
            -1.0,
            1.0,
        );
        glMatrixMode(GL_MODELVIEW);
        glLoadIdentity();
    };
    set_state();

    let mut draws = 0;
    let mut last_texture = None;
    let mut last_clip = None;
    for list in data.draw_lists() {
        let mut last_offset = None;
        for command in list.commands() {
            match command {
                DrawCmd::Elements { count, cmd_params } => {
                    let [left, top, right, bottom] = cmd_params.clip_rect;
                    let x = ((left - display_x) * scale_x).max(0.0) as i32;
                    let y = ((top - display_y) * scale_y).max(0.0) as i32;
                    let right = ((right - display_x) * scale_x).min(fb_width as f32) as i32;
                    let bottom = ((bottom - display_y) * scale_y).min(fb_height as f32) as i32;
                    if count == 0 || x >= right || y >= bottom {
                        continue;
                    }

                    unsafe {
                        let vertex = list.vtx_buffer().as_ptr().add(cmd_params.vtx_offset);
                        let vertex = vertex.cast::<u8>();
                        let indices = list.idx_buffer().as_ptr().add(cmd_params.idx_offset);
                        let stride = size_of::<DrawVert>() as i32;
                        if last_offset != Some(cmd_params.vtx_offset) {
                            glVertexPointer(
                                2, GL_FLOAT, stride, vertex.add(offset_of!(DrawVert, pos)).cast(),
                            );
                            glTexCoordPointer(
                                2, GL_FLOAT, stride, vertex.add(offset_of!(DrawVert, uv)).cast(),
                            );
                            glColorPointer(
                                4, GL_UNSIGNED_BYTE, stride, vertex.add(offset_of!(DrawVert, col)).cast(),
                            );
                            last_offset = Some(cmd_params.vtx_offset);
                        }
                        let texture = cmd_params.texture_id.id() as u32;
                        if last_texture != Some(texture) {
                            glBindTexture(GL_TEXTURE_2D, texture);
                            last_texture = Some(texture);
                        }
                        // Consecutive HUD sprites usually have the same scissor.
                        let clip = (x, y, right, bottom);
                        if last_clip != Some(clip) {
                            glScissor(x, fb_height - bottom, right - x, bottom - y);
                            last_clip = Some(clip);
                        }
                        glDrawElements(GL_TRIANGLES, count as i32, GL_UNSIGNED_SHORT, indices.cast());
                    }
                    draws += 1;
                }
                DrawCmd::ResetRenderState => {
                    set_state();
                    last_offset = None;
                    last_texture = None;
                    last_clip = None;
                }
                DrawCmd::RawCallback { callback, raw_cmd } => {
                    unsafe { callback(list.raw(), raw_cmd) };
                    last_offset = None;
                    last_texture = None;
                    last_clip = None;
                }
            }
        }
    }
    unsafe {
        glDisableClientState(GL_COLOR_ARRAY);
        glDisableClientState(GL_TEXTURE_COORD_ARRAY);
        glDisableClientState(GL_VERTEX_ARRAY);
        glDisable(GL_SCISSOR_TEST);
        glMatrixMode(GL_MODELVIEW);
        glPopMatrix();
        glMatrixMode(GL_PROJECTION);
        glPopMatrix();
    }
    if report && draws > 0 {
        let error = unsafe { glGetError() };
        log::info!(
            "vita: submitted first UI frame: {draws} draws, {} indices, {}x{}, GL error 0x{error:04x}",
            data.total_idx_count, fb_width, fb_height,
        );
    }
    draws
}
