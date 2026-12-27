//! PAL3 field party staging. Party membership and combat formation are
//! persistent. TeamOpen/TeamClose only change the actors in the current scene.
use crate::{
    GameType,
    openpal3::{directors::SceneManagerExtensions, scene::RoleController},
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::{IEntityExt, ISceneManager};

#[derive(Debug, Clone)]
pub enum SceCommandTeam {
    Open,
    Close,
}

impl SceCommand for SceCommandTeam {
    fn update(
        &mut self,
        scenes: ComRc<ISceneManager>,
        _: &Ui,
        state: &mut SceState,
        _: f32,
    ) -> bool {
        if state.asset_mgr().game() != GameType::PAL3 {
            return true;
        }
        let leader = state.global_state().role_controlled();
        if !(0..5).contains(&leader) {
            return true;
        }
        let Some(source) = scenes.get_resolved_role(state, leader) else {
            return true;
        };
        let Some(controller) = RoleController::get_role_controller(source.clone()) else {
            return true;
        };
        let layer = controller.inner::<RoleController>().nav_layer();
        let pose = *source.transform().borrow().matrix();
        let saved = state.global_state().persistent_state();
        // Huaying (5) has her own HyMode/HyFly commands.
        for member in saved.party().members().filter(|&id| id != leader) {
            let Some(entity) = scenes.get_resolved_role(state, member) else {
                continue;
            };
            let Some(owner) = RoleController::get_role_controller(entity.clone()) else {
                continue;
            };
            let role = owner.inner::<RoleController>();
            match self {
                Self::Open if !role.is_active() => {
                    // M03/1001 issues RolePathTo immediately after opening the
                    // party. Start at the leader, not the unloaded actor's origin.
                    // Preserve actors already placed by an earlier script.
                    entity.transform().borrow_mut().set_matrix(pose);
                    role.set_nav_layer(layer);
                    role.set_active(true);
                    role.idle();
                }
                Self::Close if role.is_active() => role.set_active(false),
                _ => continue,
            }
            #[cfg(target_os = "vita")]
            log::info!("PAL3 party {self:?} leader={leader} role={member} layer={layer}");
        }
        true
    }
}
