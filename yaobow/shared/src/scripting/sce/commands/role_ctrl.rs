use crate::{
    GameType,
    openpal3::{directors::SceneManagerExtensions, scene::RoleController},
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::{IEntityExt, ISceneManager};

#[derive(Debug, Clone)]
pub struct SceCommandRoleCtrl {
    role_id: i32,
}

impl SceCommand for SceCommandRoleCtrl {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        self.apply(&scene_manager, state);
        true
    }
}

impl SceCommandRoleCtrl {
    pub fn new(role_id: i32) -> Self {
        Self { role_id }
    }

    pub(crate) fn apply(&self, scenes: &ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() == GameType::PAL3 {
            self.handoff_player(scenes, state);
        }
        state.global_state_mut().set_role_controlled(self.role_id);
        state.snapshot_controlled_role(scenes);
    }

    // PAL3 0x437acf calls 0x40e5f0 with copy=1. The save loader calls
    // it with copy=0, so keep this handoff out of the global setter.
    fn handoff_player(&self, scenes: &ComRc<ISceneManager>, state: &SceState) {
        let previous = state.global_state().role_controlled();
        if !(0..5).contains(&previous) || !(0..5).contains(&self.role_id) {
            return;
        }
        let (Some(source), Some(target)) = (
            scenes.get_resolved_role(state, previous),
            scenes.get_resolved_role(state, self.role_id),
        ) else {
            return;
        };
        let (Some(old), Some(new)) = (
            RoleController::get_role_controller(source.clone()),
            RoleController::get_role_controller(target.clone()),
        ) else {
            return;
        };
        let old = old.inner::<RoleController>();
        let new = new.inner::<RoleController>();
        if previous != self.role_id {
            let pose = *source.transform().borrow().matrix();
            target.transform().borrow_mut().set_matrix(pose);
            new.set_nav_layer(old.nav_layer());
            old.set_active(false);
        }
        if !new.is_active() {
            new.set_active(true);
        }
    }
}
