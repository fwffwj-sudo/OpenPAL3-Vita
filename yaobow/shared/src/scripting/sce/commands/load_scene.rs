use crate::{
    openpal3::{
        directors::SceneManagerExtensions,
        scene::{RoleController, ScnScene},
    },
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;
use std::rc::Rc;

/// PAL3 158 (0x438f30) queues an ID for the next 0x538d60 restore.
/// The SCN object still loads, with its authored state and visibility.
#[derive(Debug, Clone)]
pub struct SceCommandObjNotLoad {
    id: i32,
}

impl SceCommandObjNotLoad {
    pub fn new(id: i32) -> Self {
        Self { id }
    }
}

impl SceCommand for SceCommandObjNotLoad {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3
            && let Ok(id) = u16::try_from(self.id)
            && !state.skip_object_restore.contains(&id)
        {
            state.skip_object_restore.push(id);
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandLoadScene {
    name: String,
    sub_name: String,
    painted: bool,
    started: bool,
    cpk_changed: bool,
    retry_after: f32,
}

impl SceCommand for SceCommandLoadScene {
    fn blocks_script(&self) -> bool {
        true
    }

    fn loads_scene(&self) -> bool {
        true
    }

    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        delta_sec: f32,
    ) -> bool {
        let staged = state.asset_mgr().game() == crate::GameType::PAL3;
        if staged && !self.painted {
            self.painted = true;
            state.render_loading(0., 0.);
            return false;
        }
        if !self.started {
            if self.retry_after > 0. {
                self.retry_after -= delta_sec.max(0.);
                state.render_load_retry();
                return false;
            }
            let resolved = state.asset_mgr().resolve_scene_block(&self.name, &self.sub_name);
            if resolved != self.sub_name {
                log::info!("PAL3 scene alias {}/{} -> {resolved}", self.name, self.sub_name);
                self.sub_name = resolved.to_owned();
            }
            #[cfg(target_os = "vita")]
            log::info!("vita: entering PAL3 scene {}/{}", self.name, self.sub_name);
            // Check both files before mutating the old scene or the save. Models
            // are still staged only after the old scene has been popped.
            let scene = match state.asset_mgr().try_load_scn(&self.name, &self.sub_name, staged) {
                Ok(scene) => scene,
                Err(error) => {
                    log::error!("Scene {}/{} not ready, retrying: {error:#}", self.name, self.sub_name);
                    self.retry_after = 1.;
                    state.render_load_retry();
                    return false;
                }
            };
            let last_scene = scene_manager.scn_scene();
            if let Some(scene) = &last_scene {
                let mut saved = state.global_state_mut().persistent_state_mut();
                scene.inner::<ScnScene>().snapshot_mechanisms(&mut saved);
                // Release the old map's models before staging its replacement.
                saved.release_current_roles();
            }
            self.cpk_changed = last_scene
                .and_then(|s| {
                    Some(s.inner::<crate::openpal3::scene::ScnScene>().name() != &self.name)
                })
                .or(Some(true))
                .unwrap();

            // Do not carry an unfinished object path or camera reference into
            // another scene (Q05/1602 leaves before the boat reaches its end).
            state.field.camera = None;
            state.field.object = None;
            state.field.tracking = false;
            state.field.pending_yaw = None;
            scene_manager.pop_scene();
            scene_manager.push_scene(scene);
            #[cfg(target_os = "vita")]
            log::info!("vita: registered PAL3 scene {}/{}", self.name, self.sub_name);
            self.started = true;
            if staged {
                state.render_loading(0., 0.);
                return false;
            }
        }
        if staged {
            let progress = scene_manager
                .scn_scene()
                .unwrap()
                .inner::<ScnScene>()
                .advance_loading();
            state.render_loading(progress, delta_sec);
            if progress < 1. {
                return false;
            }
        }
        // Consume once after the staged load, even on a first visit with no
        // saved objects (0x538e07 and 0x538f20). Never edit the source snapshot.
        let skip = std::mem::take(&mut state.skip_object_restore);
        let component = scene_manager.scn_scene();
        let scene = component.as_ref().map(|s| s.inner::<ScnScene>());
        if let Some(scene) = scene {
            scene.restore_mechanisms_except(&state.global_state().persistent_state(), &skip);
        }
        #[cfg(target_os = "vita")]
        log::info!("vita: restored PAL3 scene mechanisms {}/{}", self.name, self.sub_name);
        let e = scene_manager.get_resolved_role(state, -1).unwrap();
        let r = RoleController::get_role_controller(e.clone()).unwrap();
        r.inner::<RoleController>().set_active(true);

        {
            let mut saved = state.global_state_mut().persistent_state_mut();
            saved.set_scene_name(self.name.clone(), self.sub_name.clone());
            if let Some(scene) = scene {
                scene.bind_current_roles(&mut saved);
            }
        }
        state.snapshot_controlled_role(&scene_manager);
        if self.cpk_changed {
            let sce = Rc::new(state.asset_mgr().load_sce(&self.name));
            state.context_mut().set_sce(sce, self.name.clone());
            state.global_state_mut().bgm_source().stop();
            state.global_state_mut().play_default_bgm();
        }

        let name = format!("_{}_{}", self.name, self.sub_name);
        if staged {
            if let Some(id) = state.context().proc_id_by_name(&name) {
                state.submit_proc(id);
            }
            state.show_scene_title(&self.name, &self.sub_name);
        } else {
            state.try_call_proc_by_name(&name);
        }

        #[cfg(target_os = "vita")]
        log::info!("vita: ready PAL3 scene {}/{}", self.name, self.sub_name);
        true
    }
}

impl SceCommandLoadScene {
    pub fn new(name: String, sub_name: String) -> Self {
        Self {
            name,
            sub_name,
            painted: false,
            started: false,
            cpk_changed: false,
            retry_after: 0.,
        }
    }
}
