use std::cell::{Cell, RefCell, RefMut};
use std::rc::Rc;

use crate::{
    math::Mat44,
    rendering::{MaterialParams, RenderObject, VertexBuffer, VertexComponents},
};

use super::material::VitaGLMaterial;
use crate::components::mesh::animated_mesh::{PendingMorph, frame_poses::FramePoses};

pub struct VitaGLRenderObject {
    buffers: [u32; 2],
    pending: RefCell<Option<PendingMorph>>,
    vertices: RefCell<VertexBuffer>,
    material: Rc<VitaGLMaterial>,
    index_count: i32,
    index_type: u32,
    bounds: Cell<Option<([f32; 3], [f32; 3])>>,

    model_matrix: RefCell<Mat44>,
    uv_xform: Cell<[f32; 4]>,
    model_alpha: Cell<f32>,
}

impl RenderObject for VitaGLRenderObject {
    fn update_vertices(&self, updater: &dyn Fn(RefMut<VertexBuffer>)) {
        self.pending.take();
        updater(self.vertices.borrow_mut());
        self.bounds.set(None);
        unsafe {
            use vitagl_sys::*;
            glBindBuffer(GL_ARRAY_BUFFER, self.buffers[0]);
            glBufferData(
                GL_ARRAY_BUFFER,
                self.vertices.borrow().data().len() as i32,
                self.vertices.borrow().data().as_ptr() as *const _,
                GL_DYNAMIC_DRAW,
            );
        }
    }

    fn local_aabb(&self) -> Option<([f32; 3], [f32; 3])> {
        self.bounds.get()
    }

    fn set_uv_xform(&self, scale: [f32; 2], offset: [f32; 2]) {
        self.uv_xform.set([scale[0], scale[1], offset[0], offset[1]]);
    }

    fn set_alpha_override(&self, alpha: Option<f32>) -> bool {
        if let Some(value) = alpha {
            if !value.is_finite() || !self.material.supports_alpha_override() {
                return false;
            }
            self.model_alpha.set(value.clamp(0., 1.));
        } else {
            self.model_alpha.set(1.);
        }
        true
    }
}

impl VitaGLRenderObject {
    pub fn new(
        vertices: VertexBuffer,
        indices: Vec<u32>,
        material: Rc<VitaGLMaterial>,
        params: &MaterialParams,
        host_dynamic: bool,
    ) -> anyhow::Result<Self> {
        let mut buffers = [0; 2];
        let index_type;

        unsafe {
            use vitagl_sys::*;
            glGenBuffers(buffers.len() as i32, buffers.as_mut_ptr());
            glBindBuffer(GL_ARRAY_BUFFER, buffers[0]);
            glBufferData(
                GL_ARRAY_BUFFER,
                vertices.data().len() as i32,
                vertices.data().as_ptr() as *const _,
                if host_dynamic {
                    GL_DYNAMIC_DRAW
                } else {
                    GL_STATIC_DRAW
                },
            );
            glBindBuffer(GL_ARRAY_BUFFER, 0);

            glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, buffers[1]);
            // Both render paths use the same EBO. Large meshes must keep
            // full-width indices, small ones can discard the CPU copy too.
            if indices.iter().all(|&index| index <= u16::MAX as u32) {
                let short: Vec<u16> = indices.iter().map(|&index| index as u16).collect();
                index_type = GL_UNSIGNED_SHORT;
                glBufferData(
                    GL_ELEMENT_ARRAY_BUFFER, std::mem::size_of_val(short.as_slice()) as i32,
                    short.as_ptr().cast(), GL_STATIC_DRAW,
                );
            } else {
                index_type = GL_UNSIGNED_INT;
                glBufferData(
                    GL_ELEMENT_ARRAY_BUFFER, std::mem::size_of_val(indices.as_slice()) as i32,
                    indices.as_ptr().cast(), GL_STATIC_DRAW,
                );
            }
            glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, 0);
        }

        let bounds = if host_dynamic { None } else { vertices.aabb_min_max() };
        Ok(Self {
            buffers,
            pending: RefCell::default(),
            vertices: RefCell::new(vertices),
            material,
            index_count: indices.len() as i32,
            index_type,
            bounds: Cell::new(bounds),
            model_matrix: RefCell::new(Mat44::new_identity()),
            uv_xform: Cell::new([
                params.uv_scale[0],
                params.uv_scale[1],
                params.uv_offset[0],
                params.uv_offset[1],
            ]),
            model_alpha: Cell::new(1.),
        })
    }

    pub(crate) fn queue_pose(&self, pose: PendingMorph, bounds: ([f32; 3], [f32; 3])) {
        self.pending.replace(Some(pose));
        self.bounds.set(Some(bounds));
    }

    pub(super) fn visible_vertex_buffer(&self, poses: &mut FramePoses) -> u32 {
        poses.vertex_buffer(&self.pending, self.vertex_buffer(), |pose| {
            let bounds = self.bounds.get();
            self.update_vertices(&|vb| pose.apply(vb));
            self.bounds.set(bounds);
        })
    }

    pub fn uv_xform(&self) -> [f32; 4] {
        self.uv_xform.get()
    }

    pub fn model_alpha(&self) -> f32 {
        self.model_alpha.get()
    }

    pub fn buffers(&self) -> &[u32; 2] {
        &self.buffers
    }

    pub fn material(&self) -> &VitaGLMaterial {
        &self.material
    }

    pub fn stride(&self) -> i32 {
        self.vertices.borrow().layout().size() as i32
    }

    pub fn vertex_offset(&self) -> usize {
        self.vertices
            .borrow()
            .layout()
            .get_offset(VertexComponents::POSITION)
            .unwrap() as usize
    }

    pub fn normal_offset(&self) -> usize {
        self.vertices
            .borrow()
            .layout()
            .get_offset(VertexComponents::NORMAL)
            .unwrap() as usize
    }

    pub fn tex_coord_offset(&self) -> usize {
        self.vertices
            .borrow()
            .layout()
            .get_offset(VertexComponents::TEXCOORD)
            .unwrap() as usize
    }

    pub fn tex_coord2_offset(&self) -> usize {
        self.vertices
            .borrow()
            .layout()
            .get_offset(VertexComponents::TEXCOORD2)
            .unwrap() as usize
    }

    pub fn vertex_buffer(&self) -> u32 {
        self.buffers[0]
    }

    pub fn index_buffer(&self) -> u32 {
        self.buffers[1]
    }

    pub fn index_count(&self) -> i32 {
        self.index_count
    }

    pub fn index_type(&self) -> u32 {
        self.index_type
    }

    pub fn set_model_matrix(&self, model_matrix: Mat44) {
        self.model_matrix.replace(model_matrix);
    }

    pub fn model_matrix(&self) -> Mat44 {
        self.model_matrix.borrow().clone()
    }
}

impl Drop for VitaGLRenderObject {
    fn drop(&mut self) {
        unsafe {
            vitagl_sys::glDeleteBuffers(
                self.buffers.len() as i32,
                self.buffers.as_ptr() as *const _,
            );
        }
    }
}
