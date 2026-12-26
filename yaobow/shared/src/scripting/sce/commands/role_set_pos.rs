use crate::{
    openpal3::{directors::SceneManagerExtensions, scene::RoleController},
    scripting::sce::{SceCommand, SceState},
};

use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::IEntityExt;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandRoleSetPos {
    role_id: i32,
    nav_x: f32,
    nav_z: f32,
}

impl SceCommand for SceCommandRoleSetPos {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        let player = self.role_id == -1 || self.role_id == state.global_state().role_controlled();
        let position = {
            let role = scene_manager
                .get_resolved_role(state, self.role_id)
                .unwrap();
            let role_controller = RoleController::get_role_controller(role).unwrap();
            let controller = role_controller.inner::<RoleController>();
            let nav_layer = controller.nav_layer();
            let scn = scene_manager.scn_scene().unwrap();
            let s = scn.inner::<crate::openpal3::scene::ScnScene>();
            if player {
                let layer = s.player_script_layer(nav_layer, self.nav_x as i32, self.nav_z as i32);
                if layer != nav_layer {
                    controller.set_nav_layer(layer);
                    state.global_state_mut().persistent_state_mut().set_nav_layer(layer);
                }
                s.player_script_position(layer, self.nav_x, self.nav_z)
            } else {
                s.nav_coord_to_scene_coord(nav_layer, self.nav_x, self.nav_z)
            }
        };

        let role = scene_manager
            .get_resolved_role(state, self.role_id)
            .unwrap();
        role.transform().borrow_mut().set_position(&position);

        if player {
            state.field.snap_object();
            state.global_state_mut().persistent_state_mut().set_position(position);
        }

        true
    }
}

impl SceCommandRoleSetPos {
    pub fn new(role_id: i32, nav_x: i32, nav_z: i32) -> Self {
        Self {
            role_id,
            nav_x: nav_x as f32,
            nav_z: nav_z as f32,
        }
    }
}
