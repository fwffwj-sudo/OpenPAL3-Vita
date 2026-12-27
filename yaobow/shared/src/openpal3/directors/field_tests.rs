//! Exercise SCN entry detection, the SCE VM and scene replacement together.
use super::*;
use crate::openpal3::{
    combat::trial::TRIAL_UI,
    comdef::{IPal3DialogRendererImpl, IPal3MenuState, IPal3StatusRendererImpl},
    scene::mechanism_tests::UnusedFactory,
};
use crate::scripting::sce::vm::SceProcHooks;
use radiance::{
    application::Platform,
    audio::{AudioCustomDecoderSource, AudioMemorySource, AudioSource, AudioSourceState, Codec},
    comdef::IUiHost,
    input::{Axis, AxisState, KeyState, SyntheticInputBridge},
    scene::DefaultSceneManager,
};
use radiance_scripting::comdef::services::IInputService;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

// Match the actual WAV submitted to the audio backend. Count play requests
// rather than merely checking whether the SCE contains a sound command.
#[derive(Clone)]
struct MatchingAudio {
    wav: Arc<Vec<u8>>,
    plays: Arc<AtomicUsize>,
}
struct Source(MatchingAudio, bool);
impl AudioEngine for MatchingAudio {
    fn create_source(&self) -> Box<dyn AudioMemorySource> {
        Box::new(Source(self.clone(), false))
    }
    fn create_custom_decoder_source(&self) -> Box<dyn AudioCustomDecoderSource> {
        unreachable!()
    }
}
impl AudioMemorySource for Source {
    fn set_data(&mut self, data: Vec<u8>, codec: Codec) {
        self.1 = codec == Codec::Wav && data == *self.0.wav;
    }
}
impl AudioSource for Source {
    fn update(&mut self) {}
    fn play(&mut self, looping: bool) {
        if self.1 {
            assert!(!looping);
            self.0.plays.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn restart(&mut self) {
        self.play(false);
    }
    fn pause(&mut self) {}
    fn resume(&mut self) {}
    fn stop(&mut self) {}
    fn state(&self) -> AudioSourceState {
        AudioSourceState::Stopped
    }
}

struct Dialog;
ComObject_Pal3DialogRenderer!(super::Dialog);
impl IPal3DialogRendererImpl for Dialog {
    fn render_dialog(&self, _: ComRc<IUiHost>, _: &str, _: f32) {}
    fn render_curtain(&self, _: ComRc<IUiHost>) {}
    fn set_avatar(&self, _: &str, _: &str, _: i32) {}
    fn clear_avatar(&self) {}
    fn advance_page(&self) -> bool {
        false
    }
    fn set_curtain(&self, _: f32) {}
}

#[derive(Default)]
struct Hud {
    menu_open: std::cell::Cell<bool>,
}
ComObject_Pal3StatusRenderer!(super::Hud);
impl IPal3StatusRendererImpl for Hud {
    fn render_status(&self, _: ComRc<IUiHost>, _: f32, _: ComRc<IPal3MenuState>) {}
    fn render_notice(&self, _: ComRc<IUiHost>, _: &str) {}
    fn render_reward_notice(&self, _: ComRc<IUiHost>, _: &str, _: f32, _: i32) {}
    fn render_loading(&self, _: ComRc<IUiHost>, _: f32, _: f32) -> bool {
        true
    }
    fn set_menu_open(&self, open: bool) {
        self.menu_open.set(open);
    }
    fn open_save_menu(&self) { self.menu_open.set(true); }
    fn set_save_input(&self, _: ComRc<IInputService>) {}
    fn is_menu_open(&self) -> bool {
        self.menu_open.get()
    }
}

struct IdleInput;
impl InputEngine for IdleInput {
    fn get_key_state(&self, _: Key) -> KeyState {
        KeyState::default()
    }
    fn get_axis_state(&self, _: Axis) -> AxisState {
        AxisState::default()
    }
}

struct Route {
    director: AdventureDirector,
    manager: ComRc<ISceneManager>,
    input: Rc<RefCell<SyntheticInputBridge>>,
    ui: Rc<UiManager>,
}

impl Route {
    fn load_with_audio(
        path: &str,
        assets: &Rc<AssetManager>,
        ui: &Rc<UiManager>,
        sound: &str,
        plays: Arc<AtomicUsize>,
        hook: impl SceProcHooks + 'static,
    ) -> Self {
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let input = Rc::new(RefCell::new(SyntheticInputBridge::new(Rc::new(
            RefCell::new(IdleInput),
        ))));
        let audio = MatchingAudio {
            wav: Arc::new(assets.load_snd_data(sound).unwrap()),
            plays,
        };
        let director = AdventureDirector::load(
            path,
            assets.clone(),
            Rc::new(audio),
            input.clone(),
            ui.clone(),
            manager.clone(),
            Some(SceExecutionOptions {
                proc_hooks: vec![Box::new(hook)],
            }),
            1,
            ComRc::from_object(Dialog),
            ComRc::from_object(Hud::default()),
        )
        .unwrap();
        let route = Self {
            director,
            manager,
            input,
            ui: ui.clone(),
        };
        route.settle();
        route
    }

    fn tick(&self, dt: f32) {
        self.ui.update(dt, |_| {
            assert!(self.director.update(dt).is_none());
            // The director is owned by this test. Tick the loaded scene
            // after its director, as DefaultSceneManager does in game.
            self.manager.update(dt);
        });
    }

    // Existing temporary slots only. Exercise backup selection and retry on
    // a disposable copy without corrupting the slot used for the next leg.
    fn save(&self) {
        use std::fs;

        assert!(self.director.can_save_here());
        let vm = self.director.sce_vm();
        let state = vm.global_state().persistent_state();
        let app = state.app_name();
        let primary = std::path::Path::new(app).join("Save/1.json");
        assert!(primary.is_absolute());
        let before = fs::read(&primary).unwrap();
        let previous = PersistentState::try_load(app, 1).unwrap();
        state.try_save(1).unwrap();
        let backup = primary.with_extension("json.bak");
        assert_eq!(fs::read(&backup).unwrap(), before);

        let scratch = TestSlot::new();
        let copy = scratch.0.join("1.json");
        fs::copy(backup, copy.with_extension("json.bak")).unwrap();
        fs::write(&copy, b"{").unwrap();
        let read = || {
            let saved = PersistentState::load_from_path(app, &copy).unwrap();
            serde_json::to_value(saved).unwrap()
        };
        assert_eq!(read(), serde_json::to_value(previous).unwrap());
        state.save_to_path(&copy).unwrap();
        assert_eq!(read(), serde_json::to_value(&*state).unwrap());
        assert_eq!(fs::read(copy.with_extension("json.bak")).unwrap(), before);
    }

    fn settle(&self) {
        for _ in 0..1200 {
            self.tick(1. / 30.);
            if !self.director.is_loading() && !self.director.sce_vm().is_busy() {
                self.tick(1. / 30.);
                if !self.director.sce_vm().is_busy() {
                    return;
                }
            }
        }
        let vm = self.director.sce_vm();
        panic!(
            "scene script did not finish: {:?} {:?} {:?}",
            vm.state().context().current_proc_id(),
            vm.script_progress(),
            self.director.controlled_role_position()
        );
    }
}

fn heading(route: &Route) -> [f32; 2] {
    let vm = route.director.sce_vm();
    let player = route.manager.get_resolved_role(vm.state(), -1).unwrap();
    let pose = *player.transform().borrow().matrix();
    [-pose[0][2], -pose[2][2]]
}

fn check_heading(route: &Route, expected: [f32; 2]) {
    for (actual, want) in heading(route).into_iter().zip(expected) {
        assert!(
            (actual - want).abs() < 0.00001,
            "heading {actual} vs {want}"
        );
    }
}

fn with_scene_assets(run: impl FnOnce(&Rc<AssetManager>, &Rc<UiManager>)) {
    let _lock = TRIAL_UI.lock().unwrap_or_else(|err| err.into_inner());
    let mut platform = Platform::new();
    let ui = Rc::new(UiManager::new(&mut platform));
    ui.imgui_context()
        .context_mut()
        .fonts()
        .build_rgba32_texture();
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    ));
    run(&assets, &ui);
}

struct TestSlot(std::path::PathBuf);
impl TestSlot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "pal3-field-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(path.is_absolute());
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn app(&self) -> &str {
        self.0.to_str().unwrap()
    }
}
impl Drop for TestSlot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default, Clone)]
struct Entrances(Rc<RefCell<Vec<u32>>>);

impl SceProcHooks for Entrances {
    fn proc_begin(&self, _: &str, id: u32, _: &mut GlobalState) {
        self.0.borrow_mut().push(id);
    }

    fn proc_end(&self, _: &str, _: u32, _: &mut GlobalState) {}
}

#[path = "encamp_tests.rs"]
mod encamp_tests;
#[path = "dock_tests.rs"]
mod dock_tests;
#[path = "m16_tests.rs"]
mod m16_tests;
#[path = "m23_tests.rs"]
mod m23_tests;
// PAL3 tests movement and layer triggers on 12-unit NAV cells. Script
// placement uses a different scale and can miss a one-row transition.
fn field_cell(scene: &ScnScene, x: i32, z: i32) -> Vec3 {
    layer_cell(scene, 0, x, z)
}

fn layer_cell(scene: &ScnScene, layer: usize, x: i32, z: i32) -> Vec3 {
    let origin = scene.nav_min_coord(layer);
    let p = scene.nav().get(layer, x, z).unwrap();
    assert!(p.distance_to_border > 0, "blocked cell ({x},{z})");
    let center = Vec3::new(
        origin.x + x as f32 * 12. + 6.,
        p.height,
        origin.z + z as f32 * 12. + 6.,
    );
    assert_eq!(scene.nav().cell_at(layer, &center), Some((x, z)));
    center
}

#[path = "jump_input_tests.rs"]
mod jump_input_tests;
#[path = "dungeon_tests.rs"]
mod dungeon_tests;
#[path = "journey_tests.rs"]
mod journey_tests;
#[path = "entrance_tests.rs"]
mod entrance_tests;
#[path = "world_tests.rs"]
mod world_tests;
#[path = "state_tests.rs"]
mod state_tests;
#[path = "pharmacy_tests.rs"]
mod pharmacy_tests;
#[path = "pointer_tests.rs"]
mod pointer_tests;
#[path = "inn_tests.rs"]
mod inn_tests;
#[path = "../combat/story_route.rs"]
mod story_route;
#[path = "restore158_tests.rs"]
mod restore158_tests;
#[path = "script_plate_tests.rs"]
mod script_plate_tests;

#[path = "opening_tests.rs"]
mod opening_tests;

#[path = "wake_tests.rs"]
mod wake_tests;

// Give these controlled late-game checkpoints enough damage to keep the
// regression short. Do not replace the battle, its result or the SCE waits.
fn prepare_story_party(state: &mut PersistentState, assets: &Rc<AssetManager>, target: i32) {
    use crate::openpal3::states::stats::Attributes;
    let data = assets.stats_data();
    for slot in 0..4 {
        state.party_mut().set_in_team(slot, true);
        let level = state.stats().character(slot).unwrap().level();
        for _ in level..target {
            assert!(state.advance_level(slot, &data));
        }
        assert!(state.stats_mut().add_base_attributes(
            slot, Attributes { attack: 5000, ..Default::default() }, &data,
        ));
    }
    state.stats_mut().fill_all_resources(&data);
}

impl Route {
    fn play_story_battles(&self, stage: i32, expected: &[[u32; 6]]) {
        let mut swapped = false;
        let mut fights = 0;
        let mut settled = 0;
        let mut must_fail = false;
        for tick in 0..24000 {
            let fighting = self.director.is_in_combat();
            if fighting && fights == settled {
                let vm = self.director.sce_vm();
                let req = vm.global_state().story_battle().current().unwrap();
                let ids = req.enemies.map(Option::unwrap_or_default);
                must_fail = req.settings.must_fail;
                assert!(req.encounter_role.is_none());
                assert_eq!(expected.get(fights), Some(&ids));
                if stage == 50100 {
                    assert!(must_fail && !req.settings.game_over_enabled);
                }
                fights += 1;
            }
            let press = if fighting {
                self.director.props_mut().combat_trial.play_story_frame(false, &mut swapped)
            } else {
                tick % 4 == 1 && self.director.sce_vm().is_busy()
            };
            if press { self.input.borrow().tap(Key::GamePadEast); }
            self.tick(1. / 30.);
            self.input.borrow().end_frame();
            let vm = self.director.sce_vm();
            let global = vm.global_state();
            if fighting && !global.story_battle().suspended() {
                assert_eq!(global.story_battle().script_result(), Some(!must_fail));
                settled += 1;
            }
            if settled == expected.len() && !vm.is_busy() && global.adv_input_enabled() {
                let state = global.persistent_state();
                assert_eq!(state.get_global(i16::MIN), Some(stage));
                assert!(self.manager.scn_scene().is_some());
                assert!(self.director.controlled_role_position().is_some());
                return;
            }
        }
        let vm = self.director.sce_vm();
        panic!("blocked before {stage}, {settled}/{fights}, {:?} {:?} {:?}",
            vm.script_progress(), vm.global_state().persistent_state().get_global(i16::MIN),
            self.director.controlled_role_position());
    }
}
