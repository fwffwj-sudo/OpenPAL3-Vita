use crate::{
    openpal3::directors::SceneManagerExtensions,
    scripting::sce::{SceCommand, SceState},
};

use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandRoleSetLayer {
    role_id: i32,
    layer: i32,
}

impl SceCommand for SceCommandRoleSetLayer {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        let layer = self.layer as usize;
        let applied = scene_manager.resolve_role_mut_do(state, self.role_id, |_, role| {
            role.set_nav_layer(layer);
        });
        if applied.is_some() {
            state.snapshot_if_controlled(&scene_manager, self.role_id);
        }
        true
    }
}

impl SceCommandRoleSetLayer {
    pub fn new(role_id: i32, layer: i32) -> Self {
        Self { role_id, layer }
    }
}
