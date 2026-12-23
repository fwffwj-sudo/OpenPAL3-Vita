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
struct PortalAudio {
    wav: Arc<Vec<u8>>,
    plays: Arc<AtomicUsize>,
}
struct Source(PortalAudio, bool);
impl AudioEngine for PortalAudio {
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
        true
    }
    fn set_curtain(&self, _: f32) {}
}

struct Hud;
ComObject_Pal3StatusRenderer!(super::Hud);
impl IPal3StatusRendererImpl for Hud {
    fn render_status(&self, _: ComRc<IUiHost>, _: f32, _: ComRc<IPal3MenuState>) {}
    fn render_notice(&self, _: ComRc<IUiHost>, _: &str) {}
    fn render_reward_notice(&self, _: ComRc<IUiHost>, _: &str, _: f32, _: i32) {}
    fn render_loading(&self, _: ComRc<IUiHost>, _: f32, _: f32) -> bool {
        true
    }
    fn set_menu_open(&self, _: bool) {}
    fn open_save_menu(&self) {}
    fn set_save_input(&self, _: ComRc<IInputService>) {}
    fn is_menu_open(&self) -> bool {
        false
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

#[derive(Clone, Default)]
struct Trace {
    started: Rc<RefCell<Vec<u32>>>,
    finished: Rc<RefCell<Vec<u32>>>,
    plays: Arc<AtomicUsize>,
}
impl SceProcHooks for Trace {
    fn proc_begin(&self, name: &str, id: u32, _: &mut GlobalState) {
        assert!(name.eq_ignore_ascii_case("M23"));
        self.started.borrow_mut().push(id);
    }
    fn proc_end(&self, _: &str, id: u32, _: &mut GlobalState) {
        self.finished.borrow_mut().push(id);
    }
}

struct Route {
    director: AdventureDirector,
    manager: ComRc<ISceneManager>,
    input: Rc<RefCell<SyntheticInputBridge>>,
    ui: Rc<UiManager>,
}

impl Route {
    fn load(path: &str, assets: &Rc<AssetManager>, ui: &Rc<UiManager>, trace: &Trace) -> Self {
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let input = Rc::new(RefCell::new(SyntheticInputBridge::new(Rc::new(
            RefCell::new(IdleInput),
        ))));
        let audio = PortalAudio {
            wav: Arc::new(assets.load_snd_data("wg005").unwrap()),
            plays: trace.plays.clone(),
        };
        let director = AdventureDirector::load(
            path,
            assets.clone(),
            Rc::new(audio),
            input.clone(),
            ui.clone(),
            manager.clone(),
            Some(SceExecutionOptions {
                proc_hooks: vec![Box::new(trace.clone())],
            }),
            1,
            ComRc::from_object(Dialog),
            ComRc::from_object(Hud),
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
        panic!("M23 script did not finish");
    }

    // Plan on walkable NAV cells only. Drive the left stick through the
    // director for every step, including departures from consumed plates.
    fn walk(&self, goal: (i32, i32)) {
        use std::collections::{HashMap, VecDeque};
        assert!(!self.director.sce_vm().global_state().pass_through_wall());
        let component = self.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let pos = self.director.controlled_role_position().unwrap();
        let (x, z) = scene.scene_coord_to_nav_coord(0, &pos);
        let start = (x.floor() as i32, z.floor() as i32);
        let mut via = HashMap::from([(start, start)]);
        let mut queue = VecDeque::from([start]);
        while let Some((x, z)) = queue.pop_front() {
            if (x, z) == goal {
                break;
            }
            for cell in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                if !via.contains_key(&cell)
                    && scene
                        .nav()
                        .get(0, cell.0, cell.1)
                        .is_some_and(|p| p.distance_to_border > 0)
                {
                    via.insert(cell, (x, z));
                    queue.push_back(cell);
                }
            }
        }
        let mut path = vec![goal];
        while *path.last().unwrap() != start {
            path.push(
                *via.get(path.last().unwrap())
                    .expect("unreachable M23 target"),
            );
        }
        eprintln!("walking {start:?} -> {goal:?}, {} cells", path.len());
        for &(x, z) in path.iter().rev() {
            let target = scene.nav_coord_to_scene_coord(0, x as f32 + 0.5, z as f32 + 0.5);
            let pos = self.director.controlled_role_position().unwrap();
            let (dx, dz) = (target.x - pos.x, target.z - pos.z);
            let distance = dx.hypot(dz);
            if distance < 0.01 {
                continue;
            }
            // Invert get_moving_direction's camera projection.
            let m = self
                .manager
                .scene()
                .unwrap()
                .camera()
                .transform()
                .matrix()
                .clone();
            let sx = m[2][2] * dx - m[0][2] * dz;
            let sy = m[2][0] * dx - m[0][0] * dz;
            let scale = sx.abs().max(sy.abs());
            self.input.borrow().set_axis(Axis::LeftStickX, sx / scale);
            self.input.borrow().set_axis(Axis::LeftStickY, sy / scale);
            self.tick(distance / 175.);
            self.input.borrow().clear_axis(Axis::LeftStickX);
            self.input.borrow().clear_axis(Axis::LeftStickY);
            let actual = self.director.controlled_role_position().unwrap();
            // walk_player stops at the first substep inside a NAV exit.
            if self.director.sce_vm().is_busy() {
                self.settle();
                if self
                    .manager
                    .scn_scene()
                    .unwrap()
                    .inner::<ScnScene>()
                    .sub_name()
                    != scene.sub_name()
                {
                    return;
                }
            }
            assert!(
                (actual.x - target.x).hypot(actual.z - target.z) < 0.05,
                "missed ({x},{z}) from {pos:?}: {actual:?} vs {target:?}"
            );
        }
        self.settle();
    }

    fn check_progress(&self, trace: &Trace, used: &[u16], block: &str) {
        let vm = self.director.sce_vm();
        let save = vm.global_state().persistent_state();
        let count = save.get_global(-32720).unwrap_or_default();
        let plays = trace.plays.load(Ordering::Relaxed);
        eprintln!(
            "used {used:?}, counter {count}, wg005 {plays}, trace {:?}",
            trace.finished.borrow()
        );
        assert_eq!(save.sub_scene_name().as_deref(), Some(block));
        assert_eq!(plays, usize::from(used.len() == 4));
        assert_eq!(count, used.len().min(3) as i32);
        let states = save.mechanism_states("M23", "3").unwrap();
        for id in 1..=4 {
            assert_eq!(states[&id].remaining, u8::from(!used.contains(&id)));
        }
        assert_eq!(states[&5].remaining, 255);
        assert_eq!(
            save.object_visibility("M23", "3").unwrap()[&5],
            used.len() == 4
        );
        let mut expected = vec![103];
        expected.extend(std::iter::repeat_n(500, used.len()));
        if block == "4" {
            expected.push(105);
        }
        assert_eq!(trace.started.borrow().as_slice(), expected);
        assert_eq!(trace.finished.borrow().as_slice(), expected);
    }

    fn save(&self) {
        assert!(self.director.can_save_here());
        self.director
            .sce_vm()
            .global_state()
            .persistent_state()
            .try_save(1)
            .unwrap();
    }

    fn check_arrival(&self, block: &str, x: f32, z: f32) {
        let component = self.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        assert!(scene.name().eq_ignore_ascii_case("M23"));
        assert_eq!(scene.sub_name(), block);
        let pos = self.director.controlled_role_position().unwrap();
        let (nx, nz) = scene.scene_coord_to_nav_coord(0, &pos);
        eprintln!("M23/{block} at {nx}, {nz}");
        assert!((nx - x).abs() < 0.01 && (nz - z).abs() < 0.01);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m23_continuous_plate_route() {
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
    run_route(&assets, &ui, [4, 2, 1, 3], false);
    run_route(&assets, &ui, [3, 1, 4, 2], true);
}

fn run_route(assets: &Rc<AssetManager>, ui: &Rc<UiManager>, order: [u16; 4], reload: bool) {
    let path = std::env::temp_dir().join(format!(
        "pal3-m23-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    assert!(path.is_absolute());
    std::fs::create_dir(&path).unwrap();
    let app_name = path.to_str().unwrap();
    let mut seed = PersistentState::new(app_name.into());
    seed.stats_mut().fill_all_resources(&assets.stats_data());
    seed.set_scene_name("M23".into(), "2".into());
    // Layer 0, just outside object 2 on the second floor.
    seed.set_position(Vec3::new(981.1263, 81.066, 675.1522));
    seed.try_save(1).unwrap();
    let trace = Trace::default();
    let load = || Route::load(app_name, assets, ui, &trace);
    let mut route = load();
    route.check_arrival("2", 234.5, 207.5);
    route.walk((234, 211));
    route.check_arrival("3", 177., 123.);
    route.check_progress(&trace, &[], "3");
    let plates = [(336, 222), (336, 24), (19, 226), (19, 19)];
    for (index, &id) in order.iter().enumerate() {
        let cell = plates[id as usize - 1];
        route.walk(cell);
        let used = &order[..=index];
        route.check_progress(&trace, used, "3");
        if reload && matches!(used.len(), 2 | 4) {
            assert!(!route.director.can_save_here());
            // Both checkpoints in the second run are on the eastern plates.
            route.walk((329, cell.1));
            route.walk(cell);
            route.check_progress(&trace, used, "3");
            // The only authored save point is type 42, object 14.
            route.walk((289, 56));
            route.check_progress(&trace, used, "3");
            route.save();
            drop(route);
            route = load();
            assert!(route.director.can_save_here());
            route.check_arrival("3", 289.5, 56.5);
            route.check_progress(&trace, used, "3");
            route.walk(cell);
            route.check_progress(&trace, used, "3");
        }
        if used.len() == 2 {
            route.walk((177, 123));
            route.check_progress(&trace, used, "3");
        }
    }
    route.walk((177, 123));
    route.check_arrival("4", 88., 287.);
    route.check_progress(&trace, &order, "4");
    if reload {
        route.walk((88, 190));
        route.save();
        drop(route);
        route = load();
        route.check_arrival("4", 88.5, 190.5);
        route.check_progress(&trace, &order, "4");
    }
    drop(route);
    if reload {
        // Controlled revisit, not a claim that floor 4 leads back to 2.
        // Keep the completed floor's snapshots and global as saved. Only
        // reposition the fixture at the 103 entrance on the previous floor.
        let mut revisit = PersistentState::try_load(app_name, 1).unwrap();
        revisit.set_scene_name("M23".into(), "2".into());
        revisit.set_position(seed.position());
        revisit.try_save(1).unwrap();
        let trace = Trace::default();
        let route = Route::load(app_name, assets, ui, &trace);
        route.walk((234, 211));
        eprintln!("revisit through 103: {:?}", trace.finished.borrow());
        route.check_arrival("3", 177., 123.);
        assert_eq!(*trace.finished.borrow(), [103]);
        let vm = route.director.sce_vm();
        let save = vm.global_state().persistent_state();
        assert_eq!(save.get_global(-32720), Some(3));
        for id in 1..=4 {
            assert_eq!(save.mechanism_states("M23", "3").unwrap()[&id].remaining, 1);
        }
        assert!(!save.object_visibility("M23", "3").unwrap()[&5]);
    }
    std::fs::remove_dir_all(path).unwrap();
}
