use crate::{
    openpal3::{
        comdef::IRoleController,
        directors::SceneManagerExtensions,
        scene::{RoleAnimationRepeatMode, RoleController, RoleState},
    },
    scripting::sce::{SceCommand, SceState},
};

use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::{IScene, ISceneManager};

// Like upstream 99ff2c94 RoleActionWait, keep the actual recipient of the
// command. A later change of the controlled actor must not redirect -1.
#[derive(Clone, Default)]
pub(super) struct RoleActionWait {
    target: Option<(ComRc<IScene>, ComRc<IRoleController>)>,
    issued: bool,
}

impl std::fmt::Debug for RoleActionWait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoleActionWait")
            .field("attached", &self.target.is_some())
            .finish()
    }
}

impl RoleActionWait {
    pub(super) fn attach(
        &mut self,
        scenes: &ComRc<ISceneManager>,
        state: &SceState,
        id: i32,
    ) -> Option<ComRc<IRoleController>> {
        self.target = None;
        self.issued = false;
        let scene = scenes.scene()?;
        let entity = scenes.get_resolved_role(state, id)?;
        let role = RoleController::get_role_controller(entity)?;
        self.target = Some((scene, role.clone()));
        Some(role)
    }

    pub(super) fn poll(&mut self, scenes: &ComRc<ISceneManager>) -> bool {
        let Some((scene, owner)) = &self.target else {
            return true;
        };
        if !self.issued {
            self.issued = true;
            return false;
        }
        let role = owner.inner::<RoleController>();
        !scenes
            .scene()
            .is_some_and(|current| std::ptr::eq(&*current, &**scene))
            || !role.is_active()
            || matches!(
                role.state(),
                RoleState::Idle | RoleState::AnimationFinished | RoleState::AnimationHolding
            )
            || role.repeat_mode() == RoleAnimationRepeatMode::Loop
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandRoleShowAction {
    role_id: i32,
    action_name: String,
    repeat_mode: i32,
    wait: RoleActionWait,
}

impl SceCommand for SceCommandRoleShowAction {
    fn initialize(&mut self, scene_manager: ComRc<ISceneManager>, state: &mut SceState) {
        let repeat = match self.repeat_mode {
            r if r > 0 => RoleAnimationRepeatMode::Repeat(r),
            -1 => RoleAnimationRepeatMode::Loop,
            -2 => RoleAnimationRepeatMode::Hold,
            _ => RoleAnimationRepeatMode::Repeat(1),
        };

        if state.asset_mgr().game() == crate::GameType::PAL3 {
            if self.repeat_mode != 0
                && let Some(role) = self.wait.attach(&scene_manager, state, self.role_id)
            {
                // A hidden actor may still receive an action (Q04/431 +4957).
                // Do not attach a visible weapon or start a blocking clip.
                let actor = role.inner::<RoleController>();
                if actor.dismissed_by_script() {
                    self.wait = RoleActionWait::default();
                    return;
                }
                actor.play_script_action(&self.action_name, repeat);
                if self.action_name.eq_ignore_ascii_case("z04") {
                    let id = if self.role_id == -1 {
                        state.global_state().role_controlled()
                    } else {
                        self.role_id
                    };
                    if (0..5).contains(&id)
                        && let Some(scene) = scene_manager.scene()
                        && let Some(actor) = scene_manager.get_resolved_role(state, id)
                        && let Some(item) = state.global_state().persistent_state()
                            .stats().character(id).and_then(|c| c.equipment()[5])
                        && let Err(err) = crate::openpal3::combat::attach_script_stance(
                            &state.asset_mgr(), &scene, id as usize, actor, item,
                        )
                    {
                        log::warn!("PAL3 script weapon {item} for {id} unavailable: {err:#}");
                    }
                }
            }
            return;
        }
        let _ = scene_manager.resolve_role_mut_do(state, self.role_id, |_, r| {
            r.set_active(true);
            r.play_anim(&self.action_name, repeat);
        });
    }

    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3 {
            return (self.repeat_mode <= 0 && self.repeat_mode != -2)
                || self.wait.poll(&scene_manager);
        }
        // A looping action (`-1`) never ends — it wraps continuously instead of
        // signalling `AnimationFinished` each cycle — so the script must not
        // block on it. Treat it as fire-and-forget and advance immediately.
        if self.repeat_mode == -1 {
            return true;
        }

        scene_manager
            .resolve_role_do(state, self.role_id, |_, r| {
                let s = r.state();
                s == RoleState::Idle
                    || s == RoleState::AnimationFinished
                    || s == RoleState::AnimationHolding
            })
            .unwrap()
    }
}

impl SceCommandRoleShowAction {
    pub fn new(role_id: i32, action_name: String, repeat_mode: i32) -> Self {
        Self {
            role_id,
            action_name,
            repeat_mode,
            wait: RoleActionWait::default(),
        }
    }
}
