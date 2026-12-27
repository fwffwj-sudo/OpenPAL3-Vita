//! PAL3 field party staging. Party membership and combat formation are
//! persistent. TeamOpen/TeamClose only change the actors in the current scene.
use crate::{
    GameType,
    openpal3::{
        directors::SceneManagerExtensions,
        scene::{RoleController, ScnScene},
    },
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
        let dock = scenes.scn_scene().filter(|component| {
            let scene = component.inner::<ScnScene>();
            scene.name().eq_ignore_ascii_case("q03")
                && scene.sub_name().eq_ignore_ascii_case("q03")
                && state.context().current_proc_id() == Some(1001)
                && saved.get_global(i16::MIN) == Some(20900)
        });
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
                    // At the dock the script turns all three speakers to face
                    // the leader without first issuing individual paths. Use
                    // open cells on the quay, in the order they walk away.
                    if let Some(component) = &dock {
                        let scene = component.inner::<ScnScene>();
                        let spot = match member {
                            1 => Some((320, 164)),
                            3 => Some((324, 171)),
                            4 => Some((329, 172)),
                            _ => None,
                        };
                        if let Some((x, z)) = spot
                            && scene
                                .nav()
                                .get(layer, x, z)
                                .is_some_and(|p| p.distance_to_border > 0)
                        {
                            let at = scene.nav_coord_to_scene_coord(layer, x as f32, z as f32);
                            entity.transform().borrow_mut().set_position(&at);
                        }
                    }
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
