use std::{
    cell::{Ref, RefCell, RefMut},
    rc::Rc,
};

use crate::{
    openpal3::{
        asset_manager::AssetManager,
        combat::{
            CombatRng,
            trial::{self, StoryBattleTrial},
        },
        directors::SceneManagerExtensions,
        scene::{FieldJump, LadderTestResult, RoleAnimationRepeatMode, RoleController, ScnScene},
        states::{global_state::GlobalState, persistent_state::PersistentState, pickup::PickupSource},
    },
    scripting::sce::vm::{SceExecutionOptions, SceVm},
    utils::{get_camera_rotation, get_moving_direction},
};

use crosscom::ComRc;
use log::debug;
use radiance::{
    audio::AudioEngine,
    comdef::{IDirector, IDirectorImpl, IEntityExt, ISceneExt, ISceneManager},
    components::mesh::AnimatedMeshComponent,
    input::{InputEngine, Key},
    math::{Mat44, Vec3},
    radiance::UiManager,
};

use crate::agent_common::AgentBridge;

#[path = "field_pointer.rs"]
mod field_pointer;

pub struct AdventureDirector {
    props: RefCell<AdventureDirectorProps>,
}

#[cfg(all(test, target_os = "windows"))]
#[path = "field_tests.rs"]
mod field_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_feedback_only_sounds_for_valid_items_and_uses_actual_money_changes() {
        let data = crate::openpal3::loaders::stats::test_data();
        for (balance, amount, expected, sounds) in [
            (0, 25, "得到25文钱", 1),
            (100, -25, "失去25文钱", 0),
            (10, -25, "失去所有钱", 0),
            (0, -25, "失去所有钱", 0),
            (i32::MAX, 1, "失去所有钱", 0),
        ] {
            let mut state = PersistentState::new("OpenPAL3".into());
            state.add_money(-state.money());
            state.add_money(balance);
            let (notices, count) =
                PickupSource::Field.apply(&mut state, &data, vec![(42, amount), (-1, 0), (0, 0)]);
            assert_eq!(
                notices,
                vec![
                    format!("得到{}", data.item(42).unwrap().name),
                    expected.into()
                ]
            );
            assert_eq!(count, sounds + 1);
            assert_eq!(state.inventory().quantity(42), 1);
            assert_eq!(state.money(), balance.wrapping_add(amount).max(0));
        }
        let mut state = PersistentState::new("OpenPAL3".into());
        assert_eq!(
            PickupSource::Field.apply(&mut state, &data, vec![(-1, 0), (123456, 0)]),
            (vec![], 0)
        );
    }
}

ComObject_AdventureDirector!(super::AdventureDirector);

impl AdventureDirector {
    pub fn new(
        app_name: &str,
        asset_mgr: Rc<AssetManager>,
        audio_engine: Rc<dyn AudioEngine>,
        input_engine: Rc<RefCell<dyn InputEngine>>,
        ui: Rc<UiManager>,
        scene_manager: ComRc<ISceneManager>,
        sce_vm_options: Option<SceExecutionOptions>,
        dialog_renderer: ComRc<crate::openpal3::comdef::IPal3DialogRenderer>,
        status_renderer: ComRc<crate::openpal3::comdef::IPal3StatusRenderer>,
    ) -> Self {
        let mut p_state = PersistentState::new(app_name.to_string());
        if asset_mgr.game() == crate::GameType::PAL3 {
            p_state
                .stats_mut()
                .fill_all_resources(&asset_mgr.stats_data());
        }
        let p_state = Rc::new(RefCell::new(p_state));
        let global_state = GlobalState::new(asset_mgr.clone(), audio_engine.clone(), p_state);
        let mut sce_vm = SceVm::new(
            audio_engine.clone(),
            input_engine.clone(),
            ui.clone(),
            scene_manager.clone(),
            asset_mgr.load_init_sce(),
            "init".to_string(),
            asset_mgr.clone(),
            global_state,
            sce_vm_options,
            dialog_renderer,
            status_renderer,
        );
        sce_vm.call_proc(51);

        Self {
            props: RefCell::new(AdventureDirectorProps {
                input_engine,
                scene_manager,
                sce_vm,
                ui,
                combat_trial: StoryBattleTrial::default(),
                encounter_rng: CombatRng::new(if cfg!(test) { 6 } else { rand::random() }),
                #[cfg(test)]
                simulate_beta_encounters: false,
                map: minimap::Map::default(),
                field_jump: None,
                ladder: None,
                pointer: Default::default(),
                camera_rotation: 0.,
                portal_view_offset: None,
                layer_switch_triggered: false,
                hazard_cooldown: 0.,
                pending_load: None,
                agent_bridge: None,
            }),
        }
    }

    fn props_mut(&self) -> RefMut<'_, AdventureDirectorProps> {
        self.props.borrow_mut()
    }

    pub fn load(
        app_name: &str,
        asset_mgr: Rc<AssetManager>,
        audio_engine: Rc<dyn AudioEngine>,
        input_engine: Rc<RefCell<dyn InputEngine>>,
        ui: Rc<UiManager>,
        scene_manager: ComRc<ISceneManager>,
        sce_vm_options: Option<SceExecutionOptions>,
        slot: i32,
        dialog_renderer: ComRc<crate::openpal3::comdef::IPal3DialogRenderer>,
        status_renderer: ComRc<crate::openpal3::comdef::IPal3StatusRenderer>,
    ) -> Option<Self> {
        let mut p_state = match PersistentState::try_load(app_name, slot) {
            Ok(state) => state,
            Err(error) => {
                log::error!("Cannot load save {slot}: {error}");
                return None;
            }
        };
        let (Some(scene_name), Some(saved_block)) = (p_state.scene_name(), p_state.sub_scene_name()) else {
            log::error!("Cannot load save {}: scene or sub_scene is empty", slot);
            return None;
        };
        let sub_scene_name = asset_mgr.resolve_scene_block(&scene_name, &saved_block);
        if !asset_mgr.scene_exists(&scene_name, sub_scene_name) {
            log::error!("Cannot load save {slot}: saved scene is not installed");
            return None;
        }
        if sub_scene_name != saved_block {
            p_state.set_scene_name(scene_name.clone(), sub_scene_name.to_owned());
        }

        let native_pal3 = asset_mgr.game() == crate::GameType::PAL3;
        // Unlike Q09/fa, Q01's room initialization never starts the search.
        // A legacy save after 1013 needs the missing timer to recognize
        // the outfit, including one already in the inventory.
        if native_pal3 && scene_name.eq_ignore_ascii_case("Q01")
            && p_state.get_global(i16::MIN) == Some(30901)
        {
            p_state.hide_fight_elapsed.get_or_insert(0.);
        }
        let global_state = GlobalState::new(
            asset_mgr.clone(),
            audio_engine.clone(),
            Rc::new(RefCell::new(p_state)),
        );

        let mut sce_vm = SceVm::new(
            audio_engine.clone(),
            input_engine.clone(),
            ui.clone(),
            scene_manager.clone(),
            asset_mgr.load_sce(&scene_name),
            scene_name.clone(),
            asset_mgr.clone(),
            global_state,
            sce_vm_options,
            dialog_renderer,
            status_renderer,
        );

        // don't draw curtain when loading a save
        sce_vm.state_mut().set_curtain(0.);
        sce_vm.state_mut().try_call_proc_by_name(&format!("_{scene_name}_{sub_scene_name}"));
        if native_pal3 {
            sce_vm.recover_story_lessons();
        }

        let director = Self {
            props: RefCell::new(AdventureDirectorProps {
                input_engine,
                scene_manager: scene_manager.clone(),
                sce_vm,
                ui,
                combat_trial: StoryBattleTrial::default(),
                encounter_rng: CombatRng::new(if cfg!(test) { 6 } else { rand::random() }),
                #[cfg(test)]
                simulate_beta_encounters: false,
                map: minimap::Map::default(),
                field_jump: None,
                ladder: None,
                pointer: Default::default(),
                camera_rotation: 0.,
                portal_view_offset: None,
                layer_switch_triggered: false,
                hazard_cooldown: 0.,
                pending_load: native_pal3.then_some(SaveLoadPhase::Paint),
                agent_bridge: None,
            }),
        };
        if !native_pal3 {
            let mut props = director.props_mut();
            props.create_scene(false).ok()?;
            props.restore_scene();
        }
        Some(director)
    }

    pub fn sce_vm(&self) -> Ref<'_, SceVm> {
        Ref::map(self.props.borrow(), |p| &p.sce_vm)
    }

    pub fn sce_vm_mut(&self) -> RefMut<'_, SceVm> {
        RefMut::map(self.props.borrow_mut(), |p| &mut p.sce_vm)
    }

    /// Install the agent bridge so this director honors pause/step
    /// and exposes its tick rate to `/v1/state`. Called by
    /// `Pal3Service::set_agent_bridge` after the agent server is
    /// booted (so menus exit and a fresh `AdventureDirector` gets the
    /// bridge before its first tick).
    pub fn set_agent_bridge(&self, bridge: Rc<AgentBridge>) {
        self.props.borrow_mut().agent_bridge = Some(bridge);
    }

    /// Currently-installed bridge, if any. Used by `Pal3Service`'s
    /// agent dispatcher to inspect/replace it when a new director is
    /// pushed onto the scene manager.
    pub fn agent_bridge(&self) -> Option<Rc<AgentBridge>> {
        self.props.borrow().agent_bridge.clone()
    }

    pub fn is_loading(&self) -> bool {
        let props = self.props.borrow();
        props.pending_load.is_some()
            || props.combat_trial.loading_progress().is_some()
            || props.sce_vm.is_loading()
    }

    pub fn is_in_combat(&self) -> bool {
        self.props
            .borrow()
            .sce_vm
            .global_state()
            .story_battle()
            .suspended()
    }

    pub(crate) fn can_save_here(&self) -> bool {
        let props = self.props.borrow();
        props.pending_load.is_none()
            && props.combat_trial.loading_progress().is_none()
            && props.field_jump.is_none()
            && props.ladder.is_none()
            && props.sce_vm.state().can_save_here(&props.scene_manager)
    }

    /// Resolve the currently-controlled role entity (player slot
    /// returned by `GlobalState::role_controlled`). `None` when no
    /// scene is mounted or the role cannot be resolved.
    pub fn controlled_role_position(&self) -> Option<Vec3> {
        let p = self.props.borrow();
        if p.sce_vm.global_state().story_battle().suspended() {
            return None;
        }
        if p.scene_manager.scene().is_none() {
            return None;
        }
        let role = p.scene_manager.get_resolved_role(p.sce_vm.state(), -1)?;
        Some(role.transform().borrow().position())
    }

    /// Teleport the leader (the role returned by `role_controlled`)
    /// to `pos`. Mirrors the agent server's `/v1/player/teleport`
    /// semantics. Returns `false` when no scene/role is available.
    pub fn teleport_controlled_role(&self, pos: Vec3) -> bool {
        let p = self.props.borrow();
        if p.sce_vm.global_state().story_battle().suspended() {
            return false;
        }
        if p.scene_manager.scene().is_none() {
            return false;
        }
        let role = match p.scene_manager.get_resolved_role(p.sce_vm.state(), -1) {
            Some(r) => r,
            None => return false,
        };
        role.transform().borrow_mut().set_position(&pos);
        drop(p);
        // Mirror to persistent state so a subsequent save records the
        // teleported position.
        let mut pm = self.props.borrow_mut();
        pm.sce_vm
            .global_state_mut()
            .persistent_state_mut()
            .set_position(pos);
        true
    }
}

impl IDirectorImpl for AdventureDirector {
    fn activate(&self) {
        debug!("AdventureDirector activated");
    }

    fn update(&self, delta_sec: f32) -> Option<ComRc<IDirector>> {
        {
            let mut props = self.props_mut();
            if let Some(phase) = props.pending_load {
                match phase {
                    SaveLoadPhase::Paint => {
                        props.sce_vm.state().render_loading(0., 0.);
                        props.pending_load = Some(SaveLoadPhase::Create(0.));
                    }
                    SaveLoadPhase::Create(delay) => {
                        props.pending_load = Some(if delay > 0. {
                            SaveLoadPhase::Create(delay - delta_sec.max(0.))
                        } else if let Err(error) = props.create_scene(true) {
                            log::error!("Saved scene not ready, retrying: {error:#}");
                            SaveLoadPhase::Create(1.)
                        } else {
                            SaveLoadPhase::Load
                        });
                        if matches!(props.pending_load, Some(SaveLoadPhase::Create(_))) {
                            props.sce_vm.state().render_load_retry();
                        } else {
                            props.sce_vm.state().render_loading(0., 0.);
                        }
                    }
                    SaveLoadPhase::Load => {
                        let progress = props
                            .scene_manager
                            .scn_scene()
                            .unwrap()
                            .inner::<crate::openpal3::scene::ScnScene>()
                            .advance_loading();
                        if progress == 1. {
                            props.restore_scene();
                            props.pending_load = None;
                        }
                        props.sce_vm.state().render_loading(progress, delta_sec);
                    }
                }
                if let Some(scene) = props.scene_manager.scene() {
                    scene.set_active(false);
                }
                return None;
            }
        }
        // Honor `/v1/time/pause` + `/v1/time/step`: when an agent
        // bridge is installed and we're paused with no pending steps,
        // skip the SCE tick so movement, animations, and the VM freeze.
        // Combat still draws its UI with a zero simulation delta.
        // Stepped frames use the
        // bridge-provided fixed `dt`.
        //
        // The same borrow also reads `/v1/time/fast_forward`, which we
        // push onto the SCE state so commands can skip input-blocked
        // waits (dialog / movie) and collapse timed tweens this frame.
        let loading = self.is_loading();
        let (effective_dt, fast_forward) = match self.props.borrow().agent_bridge.as_ref() {
            Some(bridge) if loading => (delta_sec, bridge.fast_forward.get()),
            Some(bridge) => match bridge.effective_dt(delta_sec) {
                (true, dt) => (dt, bridge.fast_forward.get()),
                (false, _) if self.is_in_combat() => (0., bridge.fast_forward.get()),
                (false, _) => return None,
            },
            None => (delta_sec, false),
        };
        let mut props = self.props_mut();
        if props.sce_vm.global_state().asset_mgr().game() == crate::GameType::PAL3 {
            props
                .sce_vm
                .global_state_mut()
                .persistent_state_mut()
                .advance_play_time(effective_dt);
        }
        props.sce_vm.state_mut().set_fast_forward(fast_forward);
        props.do_update(effective_dt)
    }

    fn deactivate(&self) {
        let mut props = self.props.borrow_mut();
        let state = props.sce_vm.global_state_mut();
        state.stop_combat_travel_sounds();
        state.end_battle_bgm(false);
        state.asset_mgr().battle_ground.take();
    }
}

#[path = "minimap.rs"]
mod minimap;
#[path = "ladder.rs"]
mod ladder;

struct AdventureDirectorProps {
    map: minimap::Map,
    input_engine: Rc<RefCell<dyn InputEngine>>,
    scene_manager: ComRc<ISceneManager>,
    sce_vm: SceVm,
    ui: Rc<UiManager>,
    combat_trial: StoryBattleTrial,
    // Shared over field updates and encounters, separate from the battle RNG.
    encounter_rng: CombatRng,
    #[cfg(test)]
    simulate_beta_encounters: bool,
    field_jump: Option<FieldJump>,
    ladder: Option<ladder::Motion>,
    pointer: field_pointer::FieldPointer,
    camera_rotation: f32,
    portal_view_offset: Option<f32>,
    layer_switch_triggered: bool,
    hazard_cooldown: f32,
    pending_load: Option<SaveLoadPhase>,
    /// Agent-server bridge. `None` when the embedded HTTP listener
    /// is not running; `Some(_)` gates pause/step + provides the
    /// synthetic-input overlay backing `/v1/input/*`.
    agent_bridge: Option<Rc<AgentBridge>>,
}

#[derive(Clone, Copy)]
enum SaveLoadPhase {
    Paint,
    Create(f32),
    Load,
}

impl AdventureDirectorProps {
    fn update_combat_trial(&mut self, delta_sec: f32) -> bool {
        let pad = if delta_sec > 0. {
            trial::TrialInput::read(&*self.input_engine.borrow())
        } else {
            trial::TrialInput::default()
        };
        let active = self.combat_trial.update(
            self.sce_vm.global_state_mut(),
            &self.scene_manager,
            self.ui.ui(),
            delta_sec,
            pad,
        );
        if self.combat_trial.take_return_to_title() {
            self.sce_vm.state().request_menu_exit();
        }
        if self.combat_trial.take_encounter_rejection() {
            self.sce_vm
                .state_mut()
                .show_mechanism_notice("此场战斗暂时无法开始。".into());
        }
        active
    }

    fn create_scene(&mut self, deferred: bool) -> anyhow::Result<()> {
        let (name, sub_name) = {
            let state = self.sce_vm.global_state().persistent_state();
            (state.scene_name().unwrap(), state.sub_scene_name().unwrap())
        };
        let assets = self.sce_vm.state().asset_mgr();
        let scene = assets.try_load_scn(&name, &sub_name, deferred)?;
        self.scene_manager.unload_all_scenes();
        self.scene_manager.push_scene(scene);
        Ok(())
    }

    fn restore_scene(&mut self) {
        let component = self.scene_manager.scn_scene().unwrap();
        let scn = component.inner::<crate::openpal3::scene::ScnScene>();
        let global_state = self.sce_vm.global_state_mut();
        scn.restore_mechanisms(&global_state.persistent_state());
        scn.bind_current_roles(&mut global_state.persistent_state_mut());
        let role_entity = scn
            .get_role_entity(global_state.role_controlled())
            .unwrap_or_else(|| {
                global_state.set_role_controlled(0);
                scn.get_role_entity(0).unwrap()
            });
        let role = RoleController::get_role_controller(role_entity.clone()).unwrap();
        role.inner::<RoleController>().set_active(true);
        if global_state.asset_mgr().game() == crate::GameType::PAL3 {
            let data = global_state.asset_mgr().stats_data();
            let mut saved = global_state.persistent_state_mut();
            saved.stats_mut().clamp_resources_on_load(&data);
            let layer = saved.nav_layer().min(scn.nav().layer_count().saturating_sub(1));
            role.inner::<RoleController>().set_nav_layer(layer);
            saved.set_nav_layer(layer);
            saved.restore_facing(&mut role_entity.transform().borrow_mut());
        }
        let layer = role.inner::<RoleController>().nav_layer();
        let mut position = global_state.persistent_state().position();
        if let Some(center) = scn.restore_ladder_landing(layer, position) {
            log::info!("PAL3 restored legacy ladder position {position:?} to {center:?}");
            position = center;
            global_state.persistent_state_mut().set_position(position);
        }
        if let Some(bank) = scn.restore_jump_bank(layer, position) {
            log::info!("PAL3 restored legacy creek position {position:?} to {bank:?}");
            position = bank;
            global_state.persistent_state_mut().set_position(position);
        }
        if let Some(stand) = scn.restore_switch_stand(layer, position) {
            log::info!("PAL3 restored legacy switch position {position:?} to {stand:?}");
            position = stand;
            global_state.persistent_state_mut().set_position(position);
        }
        if let Some(landing) = scn.restore_script_landing(layer, position) {
            log::info!("PAL3 restored script landing {position:?} to {landing:?}");
            position = landing;
            global_state.persistent_state_mut().set_position(position);
        }
        if let Some(stand) = scn.restore_occupied_stand(layer, position) {
            log::info!("PAL3 moved legacy position {position:?} clear of an object to {stand:?}");
            position = stand;
            global_state.persistent_state_mut().set_position(position);
        }
        if let Some(ground) = scn.restore_field_height(layer, position) {
            log::info!("PAL3 restored saved height {} to {}", position.y, ground.y);
            position = ground;
            global_state.persistent_state_mut().set_position(position);
        }
        // A save on a landing must retain the current layer until the
        // player leaves the strip. The two grids need not overlap (M22/4).
        self.layer_switch_triggered = global_state.asset_mgr().game() == crate::GameType::PAL3
            && scn.test_nav_layer_trigger(layer, &position);
        role_entity.transform().borrow_mut().set_position(&position);
        global_state.play_default_bgm();
        if global_state.asset_mgr().game() == crate::GameType::PAL3 {
            if global_state.persistent_state().huaying_at_first_meeting() {
                scn.restore_huaying_first_meeting();
            }
            self.sce_vm.state_mut().show_scene_title(scn.name(), scn.sub_name());
        }
    }

    fn play_mechanism_sound(&mut self, sound: &str) {
        if let Ok(data) = self.sce_vm.state().asset_mgr().load_snd_data(sound) {
            let mut source = self.sce_vm.global_state().create_sound_source();
            source.set_data(data, radiance::audio::Codec::Wav);
            source.play(false);
            self.sce_vm
                .global_state_mut()
                .add_sound_source(Rc::new(RefCell::new(source)));
        }
    }

    fn test_save(&self) {
        let input = self.input_engine.borrow_mut();
        let save_slot = if input.get_key_state(Key::Num1).pressed() {
            1
        } else if input.get_key_state(Key::Num2).pressed() {
            2
        } else if input.get_key_state(Key::Num3).pressed() {
            3
        } else if input.get_key_state(Key::Num4).pressed() {
            4
        } else {
            -1
        };

        if save_slot > 0 && self.sce_vm.state().can_save_here(&self.scene_manager) {
            self.sce_vm.global_state().persistent_state().save(save_slot);
        }
    }

    fn move_role(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        delta_sec: f32,
        moving_direction: &Vec3,
        waypoint: Option<Vec3>,
    ) -> Vec3 {
        let role = scene_manager
            .get_resolved_role(self.sce_vm.state(), -1)
            .unwrap();
        let role_controller = RoleController::get_role_controller(role.clone()).unwrap();
        let before = role.transform().borrow().position();
        let mut position = before;

        let nav_layer = role_controller.inner::<RoleController>().nav_layer();
        let stride = 175. * delta_sec.clamp(0., 0.2);
        let distance = waypoint.map_or(stride, |p| stride.min((p.x-position.x).hypot(p.z-position.z)));
        let travel = Vec3::scalar_mul(distance, moving_direction);
        let requested = Vec3::add(&position, &travel);
        let scn = scene_manager.scn_scene().unwrap();
        let scene = scn.inner::<crate::openpal3::scene::ScnScene>();
        let target_position = if waypoint.is_none() && self.sce_vm.global_state().pass_through_wall() {
            requested
        } else {
            scene.walk_player(nav_layer, position, requested)
        };
        if moving_direction.norm() > 0.5
            && (target_position.x != position.x || target_position.z != position.z)
        {
            role_controller.inner::<RoleController>().run();
            let look_at = Vec3::new(target_position.x, position.y, target_position.z);
            role.transform()
                .borrow_mut()
                .look_at(&look_at)
                .set_position(&target_position);

            let global = self.sce_vm.global_state_mut();
            let pal3 = global.asset_mgr().game() == crate::GameType::PAL3;
            let mut saved = global.persistent_state_mut();
            saved.set_position(target_position);
            if pal3 {
                saved.capture_facing(&role.transform().borrow());
            }

            position = target_position
        } else {
            role_controller.inner::<RoleController>().idle();
        }

        if !scene.treasure_mouse_active() {
            self.track_field_camera(&position);
        }
        before
    }

    // Layer strips and ladders run after the frame's mechanism snapshot.
    // Saving before the next tick must see the landing, not the approach.
    fn place_field_player(&mut self, position: Vec3, switch_layer: bool) {
        let layer = self.scene_manager.resolve_role_mut_do(
            self.sce_vm.state(),
            -1,
            |entity, controller| {
                if switch_layer {
                    controller.switch_nav_layer();
                }
                entity.transform().borrow_mut().set_position(&position);
                controller.nav_layer()
            },
        );
        if let Some(layer) = layer
            && self.sce_vm.state().asset_mgr().game() == crate::GameType::PAL3
        {
            let mut saved = self.sce_vm.global_state_mut().persistent_state_mut();
            saved.set_position(position);
            saved.set_nav_layer(layer);
        }
    }

    fn track_field_camera(&self, position: &Vec3) {
        if let Some(scene) = self.scene_manager.scene() {
            let offset = if cfg!(target_os = "vita") { 464. } else { 400. };
            scene
                .camera_mut()
                .transform_mut()
                .set_position(&Vec3::new(offset, offset, offset))
                .rotate_axis_angle(&Vec3::UP, self.camera_rotation + self.portal_view_offset.unwrap_or(0.))
                .translate(position)
                .look_at(position);
        }
    }

    fn advance_field_jump(&mut self, delta_sec: f32) -> bool {
        let Some(mut jump) = self.field_jump.take() else { return false };
        let Some(role) = self.scene_manager.get_resolved_role(self.sce_vm.state(), -1) else {
            return false;
        };
        let (position, ground, landed) = jump.advance(delta_sec);
        role.transform().borrow_mut().set_position(&position);
        self.track_field_camera(&ground);
        if landed {
            if let Some(controller) = RoleController::get_role_controller(role.clone()) {
                let controller = controller.inner::<RoleController>();
                controller.idle();
                if let Some(scene) = self.scene_manager.scn_scene() {
                    let scene = scene.inner::<ScnScene>();
                    scene.set_mechanism_player(Some((role.clone(), controller.nav_layer())));
                    // A jump bypasses move_role. Process the edge on landing,
                    // before the next frame sees two points inside the same
                    // exit (M15/b1). Never test the cells in mid-air.
                    let layer = controller.nav_layer();
                    if !scene.enter_flower(layer, position, 0., true)
                        && let Some(id) = scene.walk_trigger(layer, &jump.takeoff(), &ground)
                    {
                        self.pointer = Default::default();
                        self.sce_vm.enter_nav_region(scene, id);
                    }
                }
            }
            let mut saved = self.sce_vm.global_state_mut().persistent_state_mut();
            saved.set_position(ground);
            saved.capture_facing(&role.transform().borrow());
            log::info!("PAL3 field jump landed at {ground:?}");
        } else {
            self.field_jump = Some(jump);
        }
        true
    }

    fn offer_field_jump(&mut self, scene: &ScnScene, layer: usize, from: Vec3, heading: Vec3) -> bool {
        let Some(landing) = scene.field_jump_landing(layer, from, heading) else { return false };
        let ui = self.ui.ui();
        let jump_pressed = self.input_engine.borrow().get_key_state(Key::GamePadNorth).pressed();
        let right_click = !ui.io().want_capture_mouse
            && ui.is_mouse_clicked(imgui::MouseButton::Right);
        let world = self.scene_manager.scene().unwrap();
        let camera = world.camera();
        let view_projection = Mat44::multiplied(
            camera.projection_matrix(),
            &Mat44::inversed(&camera.transform().matrix()),
        );
        let head = Vec3::add(&from, &Vec3::new(0., 98., 0.));
        let tapped = crate::scripting::sce::project_world_point(
            &view_projection, head, ui.io().display_size,
        ).and_then(|screen| {
            let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::SMALL)
                .map(|font| ui.push_font(font));
            ui.window("##PAL3 field jump")
                .position(screen, imgui::Condition::Always)
                .position_pivot([0.5, 1.])
                .title_bar(false)
                .movable(false)
                .always_auto_resize(true)
                .bg_alpha(0.)
                .build(|| ui.button(if cfg!(target_os = "vita") { "跳跃（三角键）" } else { "跳跃" }))
        }).unwrap_or(false);
        if !(jump_pressed || right_click || tapped) {
            return false;
        }
        self.start_field_jump(scene, from, landing)
    }

    fn start_field_jump(&mut self, scene: &ScnScene, from: Vec3, landing: Vec3) -> bool {
        let Some(role) = self.scene_manager.get_resolved_role(self.sce_vm.state(), -1) else {
            return false;
        };
        let Some(controller) = RoleController::get_role_controller(role.clone()) else {
            return false;
        };
        if (landing.x, landing.z) != (from.x, from.z) {
            role.transform()
                .borrow_mut()
                .look_at(&Vec3::new(landing.x, from.y, landing.z));
        }
        let controller = controller.inner::<RoleController>();
        let animation_length = controller
            .try_play_anim("c04", RoleAnimationRepeatMode::Repeat(1))
            .then(|| controller.active_animation().inner::<AnimatedMeshComponent>().morph_animation_length())
            .flatten();
        if animation_length.is_none() {
            controller.idle();
        }
        self.field_jump = Some(FieldJump::new(from, landing, animation_length));
        log::info!("PAL3 field jump {}/{} from {from:?} to {landing:?}", scene.name(), scene.sub_name());
        true
    }

    // Field obstacles check the controlled role. Use the same pose and
    // layer transfer as RoleCtrl once the script releases field input.
    fn cycle_dungeon_leader(&mut self) -> bool {
        let Some(component) = self.scene_manager.scn_scene() else { return false };
        let scene = component.inner::<ScnScene>();
        if scene.scene_type() != 2 || scene.treasure_mouse_active() {
            return false;
        }
        let current = self.sce_vm.global_state().role_controlled();
        let next = {
            let state = self.sce_vm.global_state().persistent_state();
            if !state.party().contains(current) {
                return false;
            }
            // PC 0x41dbd6 cycles the five party flags. A role can still
            // be active after a cutscene (M20/1001), including the only
            // member able to remove the next barrier.
            (1..5).map(|i| (current + i) % 5).find(|&id| {
                state.party().contains(id) && scene.get_role_entity(id).is_some()
            })
        };
        let Some(next) = next else { return false };
        crate::scripting::sce::commands::SceCommandRoleCtrl::new(next)
            .apply(&self.scene_manager, self.sce_vm.state_mut());
        true
    }

    fn do_update(&mut self, delta_sec: f32) -> Option<ComRc<IDirector>> {
        // A click beyond the opposite bank can carry a final walking leg.
        // Don't consume it while C04 is still playing. The pointer checks the
        // scene, layer and leader again before taking the first ground step.
        if self.advance_field_jump(delta_sec) {
            return None;
        }
        let mut pointer = std::mem::take(&mut self.pointer);
        if self.advance_ladder(delta_sec) {
            // Finish the arrival check before accepting the next gesture.
            // An empty story branch must not eat the release of a click
            // made on the first frame back in control.
            if self.ladder.is_none() && self.sce_vm.is_busy()
                && self.sce_vm.state().asset_mgr().game() == crate::GameType::PAL3
            {
                return self.sce_vm.update(delta_sec);
            }
            return None;
        }
        let script_was_busy = self.sce_vm.is_busy();
        let free_before = self.field_pointer_enabled();
        if self.update_combat_trial(delta_sec) {
            self.map.suspend();
            return None;
        }
        // Consume the entire gesture including its closing release before
        // HUD, jump, loot, movement or trigger handling sees it.
        if self.map_input() {
            if let Some(scene) = self.scene_manager.scene() {
                scene.set_active(false);
            }
            return None;
        }
        let was_loading = self.sce_vm.is_loading();
        let choosing_route = self.sce_vm.world_map_open();
        self.sce_vm.update(delta_sec);
        if choosing_route || self.sce_vm.world_map_open() {
            if let Some(scene) = self.scene_manager.scene() {
                scene.set_active(false);
            }
            return None;
        }
        if self.update_combat_trial(0.) {
            return None;
        }

        // Freeze the whole game world while the full-screen status (状态)
        // menu is open, but only when the player actually has control —
        // never mid-cutscene, where the SCE VM is driving animations.
        // `IScene::set_active(false)` makes the scene's per-frame entity
        // update a no-op, so NPC patrols, role animations and world
        // transforms all hold their pose; we also skip the world sim
        // below so movement/triggers stop too.
        let native_pal3 = self.sce_vm.state().asset_mgr().game() == crate::GameType::PAL3;
        let adv_enabled = self.sce_vm.global_state().adv_input_enabled();
        if adv_enabled && let Some(yaw) = self.sce_vm.take_field_yaw() {
            // Field view starts on the (+X,+Z) diagonal. PAL3 yaw is
            // measured from -Z towards +X along the viewing direction.
            self.camera_rotation = -yaw - std::f32::consts::FRAC_PI_4;
            self.portal_view_offset = Some(0.); // A scripted heading takes precedence.
        }
        #[cfg(target_os = "vita")]
        if adv_enabled
            && !was_loading
            && !self.sce_vm.is_loading()
            && self.input_engine.borrow().get_key_state(Key::GamePadStart).pressed()
        {
            let renderer = self.sce_vm.state().status_renderer();
            let opening = !renderer.is_menu_open();
            renderer.set_menu_open(opening);
            if !opening {
                // Consume START before resuming movement and world triggers.
                return None;
            }
        }
        let menu_open = self.sce_vm.state().status_renderer().is_menu_open();
        let freeze = (adv_enabled && menu_open) || was_loading || self.sce_vm.is_loading();
        if let Some(scene) = self.scene_manager.scene() {
            scene.set_active(!freeze);
        }

        if freeze {
            return None;
        }

        if let Some(scene) = self.scene_manager.scn_scene() {
            let scene = scene.inner::<crate::openpal3::scene::ScnScene>();
            let player = self
                .scene_manager
                .get_resolved_role(self.sce_vm.state(), -1)
                .and_then(|entity| {
                    let controller = RoleController::get_role_controller(entity.clone())?;
                    Some((entity, controller.inner::<RoleController>().nav_layer()))
                });
            // The two underground return rooms have high walls on opposite
            // sides. Choose the open side once. Keep stick rotation relative
            // to it, and discard the offset when returning to the upper map.
            if !native_pal3 || scene.sub_name() != "3" || !scene.name().eq_ignore_ascii_case("m06") {
                self.portal_view_offset = None;
            } else if adv_enabled && self.portal_view_offset.is_none()
                && let Some((role, layer)) = &player
            {
                let pos = role.transform().borrow().position();
                let yaw = scene.portal_entry_rotation(*layer, &pos);
                self.portal_view_offset = Some(yaw.map_or(0., |a| a - self.camera_rotation));
                if yaw.is_some() {
                    self.track_field_camera(&pos);
                }
            }
            scene.set_mechanism_player(player.clone());
            scene.set_mechanism_script_running(self.sce_vm.state().context().is_running());
            scene.set_mechanism_party_count(
                self.sce_vm
                    .global_state()
                    .persistent_state()
                    .party()
                    .members()
                    .count(),
            );
            let locked_at_input = scene.mechanism_input_locked();
            // A platform can take the player far outside the view while
            // ordinary movement is locked. Include the final landing tick.
            let follow_rider = native_pal3 && locked_at_input && scene.carrying_player();
            let focused = scene.platform_camera_target().is_some() || follow_rider;
            let procs = scene.update_mechanisms(delta_sec);
            if adv_enabled && !scene.treasure_mouse_active() {
                if let Some(target) = scene.platform_camera_target() {
                    self.track_field_camera(&target);
                } else if focused && !scene.rock_flight_active() && let Some((role, _)) = &player {
                    self.track_field_camera(&role.transform().borrow().position());
                }
            }
            scene.update_treasure_mouse(delta_sec);
            let hazard = scene.update_hazard_damage(delta_sec, &mut self.hazard_cooldown);
            let rewards = scene.take_pickup_rewards();
            let chest_rewards = scene.take_chest_rewards();
            let notices = scene.take_mechanism_notices();
            let mut reward_notices = vec![];
            let mut reward_sound_count = 0;
            let stats_data = (!rewards.is_empty() || hazard.is_some())
                .then(|| self.sce_vm.state().asset_mgr().stats_data());
            let mut damage_delta = 0;
            {
                let state = self.sce_vm.global_state_mut();
                let mut persistent = state.persistent_state_mut();
                if let Some(fraction) = hazard {
                    let party = persistent.party().clone();
                    let role = persistent.role_controlled();
                    let deltas = persistent.stats_mut().hazard_damage(
                        &party,
                        fraction,
                        stats_data.as_ref().unwrap(),
                    );
                    damage_delta = deltas.get(role as usize).copied().unwrap_or(0);
                }
                if let Some(data) = &stats_data {
                    (reward_notices, reward_sound_count) =
                        PickupSource::Field.apply(&mut persistent, data, rewards);
                }
                for reward in chest_rewards {
                    if reward.experience != 0 {
                        persistent
                            .stats_mut()
                            .add_experience(reward.role, reward.experience);
                        reward_notices.push(format!("经验增加{}", reward.experience));
                    }
                    persistent.add_favor(reward.role, reward.favor);
                    log::info!("PAL3 chest reward: {reward:?}");
                }
                scene.snapshot_mechanisms(&mut persistent);
                if let Some((entity, layer)) = player.filter(|_| native_pal3) {
                    // The final ride tick can land on a different NAV layer.
                    // Capture it together with the new coordinates.
                    let layer = if follow_rider {
                        RoleController::get_role_controller(entity.clone())
                            .map_or(layer, |c| c.inner::<RoleController>().nav_layer())
                    } else {
                        layer
                    };
                    let transform = entity.transform();
                    let pose = transform.borrow();
                    persistent.set_position(pose.position());
                    persistent.set_nav_layer(layer);
                    persistent.capture_facing(&pose);
                }
            }
            if !notices.is_empty() {
                self.sce_vm
                    .state_mut()
                    .show_mechanism_notice(notices.join("\n"));
            }
            self.sce_vm.state_mut().show_reward_notices(reward_notices);
            if damage_delta < 0 {
                self.sce_vm.state_mut().show_hazard_damage(damage_delta);
                let role = self.sce_vm.global_state().role_controlled();
                if let Some(sound) =
                    ["we015", "we016", "we017", "we018", "we019"].get(role as usize)
                {
                    self.play_mechanism_sound(sound);
                }
            }
            for sound in scene.take_mechanism_sounds() {
                self.play_mechanism_sound(&sound);
            }
            for _ in 0..reward_sound_count {
                self.play_mechanism_sound("wa006");
            }
            let scheduled = !procs.is_empty();
            for proc_id in procs {
                self.sce_vm.call_proc(proc_id);
            }
            // PC tests ordinary movement before updating object queues.
            // Releasing a wait here permits input on the following tick.
            if locked_at_input || scheduled || scene.mechanism_input_locked() {
                return None;
            }
        }
        if !adv_enabled {
            return None;
        }

        if self.scene_manager.scene().is_none() {
            return None;
        }

        // R remains the city flight shortcut outside dungeons. A switch
        // cancels the old leader's pointer path and consumes the frame.
        if free_before && self.field_pointer_enabled()
            && [Key::GamePadR, Key::R].into_iter().any(|key| {
                self.input_engine.borrow().get_key_state(key).pressed()
            })
            && self.cycle_dungeon_leader()
        {
            return None;
        }

        self.sce_vm
            .global_state_mut()
            .persistent_state_mut()
            .advance_encounter_items(delta_sec);
        self.test_save();

        let mut moving_direction = get_moving_direction(
            self.input_engine.clone(),
            self.scene_manager.scene().unwrap(),
        );
        let mut waypoint = None;
        let mut arrived = None;
        if free_before && self.field_pointer_enabled() && moving_direction.norm() < 0.5 {
            (waypoint, arrived) = self.field_pointer_step(&mut pointer, &mut moving_direction);
        } else {
            pointer = Default::default();
        }
        let before_move = self.move_role(
            self.scene_manager.clone(), delta_sec, &moving_direction, waypoint,
        );

        self.camera_rotation =
            get_camera_rotation(self.input_engine.clone(), self.camera_rotation, delta_sec);

        let (position, nav_layer, player_forward, leader) = {
            let role = self
                .scene_manager
                .get_resolved_role(self.sce_vm.state(), -1)
                .unwrap();
            let r = RoleController::get_role_controller(role.clone()).unwrap();
            let transform = role.transform();
            let transform = transform.borrow();
            let matrix = transform.matrix();
            (
                transform.position(),
                r.inner::<RoleController>().nav_layer(),
                Vec3::new(-matrix[0][2], 0., -matrix[2][2]),
                role.clone(),
            )
        };

        let scene_rc = self.scene_manager.scn_scene().unwrap();
        if !self.sce_vm.is_busy() {
            let scene = scene_rc.inner::<crate::openpal3::scene::ScnScene>();
            if native_pal3 && self.sce_vm.state_mut().update_hide_fight(
                scene, nav_layer, &position, delta_sec,
            ) {
                return None;
            }
            let heading = if moving_direction.norm() > 0.5 {
                moving_direction
            } else {
                player_forward
            };
            if scene.enter_well_lift(nav_layer, position)
                || scene.enter_flower(nav_layer, position, delta_sec, false)
            {
                return None;
            }
            if scene.enter_pressure_plate(nav_layer, &position) {
                for pid in scene.take_mechanism_procs() {
                    self.sce_vm.call_proc(pid);
                }
                return None;
            }
            if self.offer_field_jump(scene, nav_layer, position, heading) {
                return None;
            }
        }
        let proc_id_opt = {
            let s = scene_rc.inner::<crate::openpal3::scene::ScnScene>();
            s.walk_trigger(nav_layer, &before_move, &position)
        };
        if let Some(proc_id) = proc_id_opt {
            let scene = scene_rc.inner::<crate::openpal3::scene::ScnScene>();
            self.sce_vm.enter_nav_region(scene, proc_id);
        }

        #[cfg(vita)]
        let beta_encounters = crate::ydirs::VITA_BETA_BUILD.is_some();
        #[cfg(not(vita))]
        let beta_encounters = false;
        #[cfg(test)]
        let beta_encounters = beta_encounters || self.simulate_beta_encounters;
        // Only stop ordinary contact and pursuit. Region scripts, patrols,
        // mechanisms and SCE battle requests keep their normal paths.
        let encounters_enabled = !self.sce_vm.is_busy()
            && native_pal3
            && beta_encounters
            && !self.sce_vm.global_state().persistent_state().skip_field_battles;
        let scene = scene_rc.inner::<crate::openpal3::scene::ScnScene>();
        scene.step_patrols(delta_sec, encounters_enabled);
        let items = self
            .sce_vm
            .global_state()
            .persistent_state()
            .encounter_items();
        if items.show_count()
            && let Some(root) = self.scene_manager.scene()
        {
            let camera = root.camera();
            let projection = Mat44::multiplied(
                camera.projection_matrix(),
                &Mat44::inversed(&camera.transform().matrix()),
            );
            let ui = self.ui.ui();
            let draw = ui.get_background_draw_list();
            let size = ui.io().display_size;
            for (point, count) in scene.enemy_counts() {
                if let Some([x, y]) =
                    crate::scripting::sce::project_world_point(&projection, point, size)
                {
                    draw.add_text(
                        [x, y - 0.05 * size[1]],
                        [0.78, 0.78, 0.78, 1.],
                        count.to_string(),
                    );
                }
            }
        }
        if encounters_enabled {
            if let Some((role, enemies, opening)) =
                scene.step_encounters(&leader, items, &mut self.encounter_rng, delta_sec)
                && self
                    .sce_vm
                    .global_state_mut()
                    .request_encounter(role, enemies, opening)
                    .is_ok()
            {
                log::info!(
                    "PAL3 map encounter {}/{} role {role}, enemies={enemies:?}, candidate={opening:?}",
                    scene.name(),
                    scene.sub_name()
                );
                return None;
            }
        }

        let nav_layer_triggered = scene.test_nav_layer_trigger(nav_layer, &position);
        if nav_layer_triggered {
            if !self.layer_switch_triggered
                && (!native_pal3 || !self.sce_vm.is_busy())
                && let Some(landing) = scene.layer_landing(nav_layer, position, moving_direction)
            {
                self.place_field_player(landing, true);
                self.layer_switch_triggered = true;
                if native_pal3 {
                    self.track_field_camera(&landing);
                    return None;
                }
            }
        } else {
            self.layer_switch_triggered = false;
        }

        // A PAL3 layer change above already discarded the old path. A fresh
        // click on the destination strip must survive until we walk off it,
        // even when both sides of the stairs have a trigger (Q02/n07).
        if (!nav_layer_triggered || (native_pal3 && self.layer_switch_triggered))
            && !self.sce_vm.is_busy()
        {
            self.pointer = pointer;
            if let Some(target) = arrived {
                self.finish_field_click(scene, nav_layer, position, target);
                return None;
            }
        }

        let interact_pressed = {
            let input = self.input_engine.borrow();
            input.get_key_state(Key::F).pressed()
                || input.get_key_state(Key::GamePadEast).pressed()
        };
        // The same confirm edge must not dismiss a dialogue AND start a
        // fresh field action. Q01/155 waits before its scene transfer and
        // leaves input enabled. Re-entering it can prevent the transfer.
        if interact_pressed && (!native_pal3 || (!script_was_busy && !self.sce_vm.is_busy())) {
            self.pointer = Default::default();
            if let Some(proc_id) = scene.activate_area(nav_layer, &position, None) {
                self.sce_vm.call_proc(proc_id);
                return None;
            }
            if scene.mechanism_input_locked() {
                return None;
            }

            // M25/2: a nearby interaction can take the press and lock the
            // actor even on the exact upper landing. Reserve just the authored
            // cell for a valid crossing. Adjacent pickups keep their priority.
            let ladder = scene.test_ladder(nav_layer, &position);
            if let Some(LadderTestResult::Traverse { id, entry, landing, layer }) = ladder
                && self.sce_vm.state().asset_mgr().game() == crate::GameType::PAL3
                && !self.sce_vm.is_busy()
                && scene.nav().cell_at(nav_layer, &position) == scene.nav().cell_at(nav_layer, &entry)
            {
                self.start_ladder(id, position, entry, landing, layer);
                return None;
            }

            let proc_id = scene.interact_mechanism(nav_layer, &position).unwrap_or_else(|| {
                scene.test_item_trigger(&position).or_else(|| {
                    scene.test_role_trigger(&position, self.sce_vm.global_state().role_controlled())
                })
            });
            if let Some(proc_id) = proc_id {
                self.sce_vm.call_proc(proc_id);
                return None;
            }
            if scene.mechanism_input_locked() {
                return None;
            }
            if let Some(ladder) = ladder {
                self.use_ladder(position, ladder);
            }
        }

        None
    }
}
