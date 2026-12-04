use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::IEntityExt;
use radiance::comdef::ISceneManager;
use radiance::math::Vec3;

use crate::{
    openpal3::{
        directors::SceneManagerExtensions, scene::RoleController,
        states::persistent_state::HuayingMode,
    },
    scripting::sce::{SceCommand, SceState},
};

#[derive(Debug, Clone)]
pub struct SceCommandHyMode(i32);

impl SceCommandHyMode {
    pub fn new(mode: i32) -> Self {
        Self(mode)
    }
}

impl SceCommand for SceCommandHyMode {
    fn update(&mut self, scenes: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() != crate::GameType::PAL3 {
            return true;
        }
        let mode = match self.0 {
            0 => HuayingMode::Hidden,
            1 => HuayingMode::Following,
            2 => HuayingMode::Scripted,
            _ => {
                log::warn!("Unsupported PAL3 Huaying mode {}", self.0);
                return true;
            }
        };
        state.global_state_mut().persistent_state_mut().set_huaying_mode(mode);
        if mode == HuayingMode::Following {
            if let Some(scene) = scenes.scn_scene()
                && let Some(leader) = scenes.get_resolved_role(state, -1)
                && let Some(controller) = RoleController::get_role_controller(leader.clone())
                && controller.inner::<RoleController>().is_active()
            {
                scene.inner::<crate::openpal3::scene::ScnScene>().follow_with_huaying(
                    &leader, controller.inner::<RoleController>().nav_layer(), 0.,
                );
            }
        } else {
            scenes.resolve_role_mut_do(state, 5, |entity, controller| {
                let visible = mode == HuayingMode::Scripted;
                if controller.is_active() != visible || entity.visible() != visible {
                    controller.set_active(visible);
                }
            });
        }
        log::info!("PAL3 Huaying mode: {mode:?}");
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandHyFly {
    position_x: f32,
    position_y: f32,
    position_z: f32,
}

impl SceCommand for SceCommandHyFly {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        let Some(entity) = scene_manager.get_resolved_role(state, 5) else { return true; };
        let Some(role_controller) = RoleController::get_role_controller(entity.clone()) else { return true; };
        entity.transform().borrow_mut().set_position(&Vec3::new(
            self.position_x,
            self.position_y,
            self.position_z,
        ));
        role_controller.inner::<RoleController>().idle();
        true
    }
}

impl SceCommandHyFly {
    pub fn new(position_x: f32, position_y: f32, position_z: f32) -> Self {
        Self {
            position_x,
            position_y,
            position_z,
        }
    }
}
