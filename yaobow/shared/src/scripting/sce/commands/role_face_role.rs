use crate::openpal3::directors::SceneManagerExtensions;
use crate::scripting::sce::{SceCommand, SceState};

use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::IEntityExt;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandRoleFaceRole {
    role_id: i32,
    role_id2: i32,
}

impl SceCommand for SceCommandRoleFaceRole {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        let Some(role) = scene_manager.get_resolved_role(state, self.role_id) else {
            log::error!("Cannot find role {}", self.role_id);
            return true;
        };
        let Some(target) = scene_manager.get_resolved_role(state, self.role_id2) else {
            log::error!("Cannot find role {}", self.role_id2);
            return true;
        };
        // Resolve -1 before borrowing mutably: both ids may name the leader.
        let position = target.transform().borrow().position();
        super::Direction::face_target(&mut role.transform().borrow_mut(), position, false);
        state.snapshot_if_controlled(&scene_manager, self.role_id);
        true
    }
}

impl SceCommandRoleFaceRole {
    pub fn new(role_id: i32, role_id2: i32) -> Self {
        Self { role_id, role_id2 }
    }
}
