//! PAL3 opening and opcode 72, measured in script ticks, excluding staged I/O.
use super::*;
use crate::openpal3::scene::RoleState;

#[derive(Clone, Default)]
struct Events(Rc<RefCell<Vec<(u32, bool)>>>);

impl SceProcHooks for Events {
    fn proc_begin(&self, _: &str, id: u32, _: &mut GlobalState) {
        self.0.borrow_mut().push((id, true));
    }
    fn proc_end(&self, name: &str, id: u32, _: &mut GlobalState) {
        if id == 51 {
            assert_eq!(name, "init");
        }
        self.0.borrow_mut().push((id, false));
    }
}

#[derive(Default)]
struct PanelState {
    avatar: Option<(String, String, i32)>,
    text: String,
    delta: f32,
    more: bool,
}

#[derive(Clone, Default)]
struct Panel(Rc<RefCell<PanelState>>);

ComObject_Pal3DialogRenderer!(super::Panel);
impl IPal3DialogRendererImpl for Panel {
    fn render_dialog(&self, _: ComRc<IUiHost>, text: &str, dt: f32) {
        let mut state = self.0.borrow_mut();
        state.text = text.to_owned();
        state.delta = dt;
    }
    fn render_curtain(&self, _: ComRc<IUiHost>) {}
    fn set_avatar(&self, role: &str, face: &str, side: i32) {
        self.0.borrow_mut().avatar = Some((role.into(), face.into(), side));
    }
    fn clear_avatar(&self) {
        *self.0.borrow_mut() = PanelState::default();
    }
    fn advance_page(&self) -> bool {
        std::mem::take(&mut self.0.borrow_mut().more)
    }
    fn set_curtain(&self, _: f32) {}
}

fn start(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    story: i32,
) -> (Route, Events, Arc<AtomicUsize>) {
    start_with_panel(assets, ui, story, Panel::default())
}

fn start_with_panel(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    story: i32,
    panel: Panel,
) -> (Route, Events, Arc<AtomicUsize>) {
    let events = Events::default();
    let plays = Arc::new(AtomicUsize::new(0));
    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    let input = Rc::new(RefCell::new(SyntheticInputBridge::new(Rc::new(
        RefCell::new(IdleInput),
    ))));
    let director = AdventureDirector::new(
        "pal3-opening-test",
        assets.clone(),
        Rc::new(MatchingAudio {
            wav: Arc::new(assets.load_snd_data("we046").unwrap()),
            plays: plays.clone(),
        }),
        input.clone(),
        ui.clone(),
        manager.clone(),
        Some(SceExecutionOptions {
            proc_hooks: vec![Box::new(events.clone())],
        }),
        ComRc::from_object(panel),
        ComRc::from_object(Hud::default()),
    );
    director
        .sce_vm_mut()
        .global_state_mut()
        .persistent_state_mut()
        .set_global(-32768, story);
    let route = Route {
        director,
        manager,
        input,
        ui: ui.clone(),
    };
    (route, events, plays)
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_opening_entry_precedes_story_in_extra_tick() {
    with_scene_assets(|assets, ui| {
        for (hz, resume) in [(30, 79), (60, 154)] {
            for story in [0, 30800] {
                let (route, events, plays) = start(assets, ui, story);
                let dt = 1. / hz as f32;
                // Skip only pal3op. Use real staged loading and normal speed thereafter.
                ui.update(dt, |_| {
                    let mut vm = route.director.sce_vm_mut();
                    vm.state_mut().set_fast_forward(true);
                    vm.update(dt);
                    vm.state_mut().set_fast_forward(false);
                    assert_eq!(vm.script_progress().0, Some(39));
                    assert_eq!(vm.state().run_mode(), 2);
                });
                for _ in 0..1200 {
                    if !route.director.is_loading() {
                        break;
                    }
                    route.tick(dt);
                }
                {
                    let vm = route.director.sce_vm();
                    eprintln!(
                        "Q01 {hz} Hz story={story} {:?} {:?} {:?}",
                        events.0.borrow(),
                        vm.state().context().current_proc_id(),
                        vm.script_progress()
                    );
                    assert_eq!(
                        *events.0.borrow(),
                        [
                            (51, true),
                            (1511, true),
                            (1001, true),
                            (51, false),
                            (1511, false)
                        ]
                    );
                    assert_eq!(vm.task_progress(), [(1001, 100, 1, 1)]);
                    assert_eq!(vm.state().run_mode(), 1);
                    assert_eq!(vm.script_progress(), (Some(100), 1, false));
                    assert!(!vm.global_state().adv_input_enabled());
                    let scene = route.manager.scn_scene().unwrap();
                    let scene = scene.inner::<ScnScene>();
                    assert!(scene.get_root_object(4).unwrap().visible());
                    assert_eq!(scene.get_root_object(9).unwrap().visible(), story == 0);
                }
                for frame in 2..=resume {
                    route.tick(dt);
                    let vm = route.director.sce_vm();
                    assert_eq!(
                        vm.script_progress(),
                        (
                            Some(if frame == resume { 140 } else { 100 }),
                            usize::from(frame != resume - 1),
                            false
                        ),
                        "frame {frame}"
                    );
                    assert_eq!(plays.load(Ordering::Relaxed), usize::from(frame == resume));
                    assert!(!vm.global_state().adv_input_enabled());
                }
                // This audio fixture always reports Stopped. All six plays
                // finish in the background while the sole Idle wait remains.
                for _ in 0..7 {
                    route.tick(dt);
                    assert_eq!(
                        route.director.sce_vm().script_progress(),
                        (Some(140), 1, false)
                    );
                }
                assert_eq!(plays.load(Ordering::Relaxed), 6);
            }
        }
    });
}

fn tick_story(route: &Route, dt: f32, key: Option<Key>) {
    if let Some(key) = key {
        route.input.borrow().tap(key);
    }
    route.tick(dt);
    route.input.borrow().end_frame();
}

fn check_shot(route: &Route, close: bool) {
    let vm = route.director.sce_vm();
    assert!(!vm.global_state().adv_input_enabled());
    let (eye, direction, radius) = if close {
        (
            Vec3::new(139.69, 145.39, 441.43),
            Vec3::new(-0.276010, -0.255952, -0.926449),
            568.,
        )
    } else {
        (
            Vec3::new(308.31, 229.44, 468.61),
            Vec3::new(-0.516770, -0.333478, -0.788506),
            688.,
        )
    };
    assert_eq!(vm.scripted_camera(), Some((false, radius)));
    let scene = route.manager.scene().unwrap();
    let camera = scene.camera();
    let matrix = camera.transform().matrix();
    let forward = Vec3::new(-matrix[0][2], -matrix[1][2], -matrix[2][2]);
    assert!(Vec3::sub(&camera.transform().position(), &eye).norm() < 0.001);
    assert!(Vec3::sub(&forward, &direction).norm() < 0.00001);
}

#[derive(Default)]
struct Images(Vec<i64>);

impl radiance_scripting::TextureResolver for Images {
    fn resolve(&mut self, id: i64) -> Option<imgui::TextureId> {
        self.0.push(id);
        Some(imgui::TextureId::new(1))
    }
}

fn enter_dialogue(assets: &Rc<AssetManager>, ui: &Rc<UiManager>, dt: f32) -> (Route, Panel) {
    let panel = Panel::default();
    let (route, _, _) = start_with_panel(assets, ui, 0, panel.clone());
    let cache =
        radiance_scripting::services::texture_cache::ImguiTextureCache::new(Rc::new(UnusedFactory));
    route
        .director
        .sce_vm()
        .state()
        .install_menu_preview(Rc::new(RefCell::new(cache)));
    ui.update(dt, |_| {
        let mut vm = route.director.sce_vm_mut();
        vm.state_mut().set_fast_forward(true);
        vm.update(dt);
        vm.state_mut().set_fast_forward(false);
    });
    for _ in 0..4000 {
        let (pc, count, _) = route.director.sce_vm().script_progress();
        if pc == Some(609) && count == 0 {
            check_shot(&route, false);
            return (route, panel);
        }
        let key = matches!(pc, Some(310 | 478)).then_some(Key::Space);
        tick_story(&route, dt, key);
    }
    panic!("Q01/1001 did not reach +609");
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_dialogue_choice_waits_for_circle_after_cross() {
    use crate::scripting::sce::{SceCommand, commands::SceCommandDlgSel};

    with_scene_assets(|assets, ui| {
        let dt = 1. / 30.;
        let (route, _) = enter_dialogue(assets, ui, dt);
        let choice = RefCell::new(SceCommandDlgSel::new(vec!["是".into(), "否".into()]));
        let frame = |key| {
            if let Some(key) = key {
                route.input.borrow().tap(key);
            }
            let done = std::cell::Cell::new(false);
            ui.update(dt, |frame| {
                done.set(choice.borrow_mut().update(
                    route.manager.clone(),
                    frame,
                    route.director.sce_vm_mut().state_mut(),
                    dt,
                ));
            });
            route.input.borrow().end_frame();
            done.get()
        };
        assert!(!frame(Some(Key::GamePadEast)));
        assert!(!frame(None));
        assert!(!frame(Some(Key::GamePadDPadDown)));
        assert!(!frame(Some(Key::GamePadSouth)));
        assert!(frame(Some(Key::GamePadEast)));
        let mut vm = route.director.sce_vm_mut();
        assert_eq!(vm.state_mut().context_mut().current_proc_context_mut().get_dlgsel(), 1);
    });
}

fn check_pair(route: &Route, images: &Images, hz: usize, tick: usize, marks: bool) {
    let vm = route.director.sce_vm();
    let slots = vm.state().emote_progress();
    assert_eq!(slots.len(), if marks { 2 } else { 0 });
    assert_eq!(
        images.0.len(),
        slots.len(),
        "emote draw calls at tick {tick}"
    );
    if marks {
        assert_eq!(images.0[0], images.0[1]);
    }
    for (index, (slot, role, id, frame)) in slots.iter().enumerate() {
        let expected = route
            .manager
            .get_resolved_role(vm.state(), [-1, 1][index])
            .unwrap();
        assert!(std::ptr::eq(&**role, &*expected));
        assert!(role.visible());
        let expected_frame = ((tick - 1) / (hz / 5)).min(9) as u8;
        assert_eq!((*slot, *id, *frame), (index, 2, expected_frame));
    }
}

fn check_line(panel: &Panel, visible: bool, dt: f32) {
    let dialog = panel.0.borrow();
    if visible {
        assert_eq!(dialog.avatar, Some(("104".into(), "104E".into(), 1)));
        assert_eq!(dialog.text, "少女：\n呀！有人！");
        assert_eq!(dialog.delta, dt);
    } else {
        assert!(dialog.avatar.is_none() && dialog.text.is_empty());
    }
}

fn check_next_shot(route: &Route, panel: &Panel, hz: usize, early: bool) {
    let dt = 1. / hz as f32;
    let role = route
        .manager
        .get_resolved_role(route.director.sce_vm().state(), 1)
        .unwrap();
    let player = route
        .manager
        .get_resolved_role(route.director.sce_vm().state(), -1)
        .unwrap();
    let controller = RoleController::get_role_controller(player).unwrap();
    let actor = controller.inner::<RoleController>();
    let transform = role.transform();
    let facing = || {
        let transform = transform.borrow();
        let m = transform.matrix();
        Vec3::new(m[0][2], m[1][2], m[2][2])
    };
    let before = facing();
    assert!((before.norm() - 1.).abs() < 0.001);
    tick_story(route, dt, None);
    check_shot(route, false);
    assert!(Vec3::add(&facing(), &before).norm() < 0.001);
    assert_eq!(route.director.sce_vm().task_progress(), [(1001, 803, 1, 2)]);
    assert_eq!(
        panel.0.borrow().avatar,
        Some(("101".into(), "101K".into(), 0))
    );
    assert_eq!(panel.0.borrow().text, "景天：\n小贼！站住！");
    assert_eq!(actor.active_animation_name(), "j05");
    let playback = actor.playback_id();

    // +731 j05(-2) pauses at the MV3 hold event. +803/221 registers
    // a new wait while the same role finishes this playback of j05.
    let hold = if hz == 30 { 38 } else { 76 };
    let resume = if hz == 30 { 13 } else { 25 };
    let press = if early { 2 } else { 2 * hz };
    for age in 1..=hold.max(press) {
        tick_story(route, dt, (age == press).then_some(Key::GamePadEast));
        let waits = usize::from(age < hold) + usize::from(age < press);
        assert_eq!(
            route.director.sce_vm().task_progress(),
            [(1001, 803, 1, waits)],
            "{hz} Hz hold age {age}"
        );
        assert_eq!(panel.0.borrow().avatar.is_some(), age < press);
        assert_eq!(actor.playback_id(), playback);
        // The scene advances after dispatch. The VM polls on the next tick.
        assert_eq!(
            actor.state(),
            if age + 1 < hold {
                RoleState::PlayingAnimation
            } else {
                RoleState::AnimationHolding
            }
        );
        check_shot(route, false);
    }
    for age in 0..=resume {
        tick_story(route, dt, None);
        assert_eq!(
            route.director.sce_vm().task_progress(),
            [(1001, 811, 1, usize::from(age < resume))],
            "{hz} Hz resumed age {age}"
        );
        if age + 1 < resume {
            assert_eq!(actor.playback_id(), playback);
            assert_eq!(actor.state(), RoleState::PlayingAnimation);
        } else {
            assert_eq!(actor.state(), RoleState::Idle);
        }
        check_shot(route, false);
    }
    let idle_end = if hz == 30 { 31 } else { 62 };
    for age in 0..=idle_end {
        tick_story(route, dt, None);
        assert_eq!(
            route.director.sce_vm().task_progress(),
            [(1001, 831, 1, usize::from(age < idle_end))]
        );
        assert!(Vec3::sub(&facing(), &before).norm() < 0.001);
        check_shot(route, false);
    }
    // +859 changes the eye in the same batch as +839's walk.
    for _ in 0..(2 * hz) {
        tick_story(route, dt, None);
        check_shot(route, true);
        let vm = route.director.sce_vm();
        if vm.script_progress().0 == Some(1035) {
            break;
        }
        assert_eq!(vm.script_progress().0, Some(895));
    }
    let vm = route.director.sce_vm();
    assert_eq!(vm.task_progress(), [(1001, 1035, 1, 3)]);
    let slots = vm.state().emote_progress();
    assert_eq!(slots.len(), 1);
    assert_eq!((slots[0].0, slots[0].2, slots[0].3), (0, 4, 0));
    assert_eq!(
        panel.0.borrow().avatar,
        Some(("104".into(), "104J".into(), 1))
    );
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_opening_emotes_share_a_frame_but_not_a_wait() {
    with_scene_assets(|assets, ui| {
        for hz in [30, 60] {
            let dt = 1. / hz as f32;
            let release_action = if hz == 30 { 52 } else { 102 };
            let release_marks = 2 * hz + 2;
            let images = Rc::new(RefCell::new(Images::default()));
            ui.set_texture_resolver(images.clone());
            // No key, opening tick, early, simultaneous and late confirmation.
            for confirm in [0, 1, 2, release_marks, 3 * hz] {
                let (route, panel) = enter_dialogue(assets, ui, dt);
                let player = route
                    .manager
                    .get_resolved_role(route.director.sce_vm().state(), -1)
                    .unwrap();
                let controller = RoleController::get_role_controller(player).unwrap();
                let actor = controller.inner::<RoleController>();
                let end = if confirm < 2 {
                    4 * hz
                } else {
                    confirm.max(release_marks)
                };
                for tick in 1..=end {
                    let click = tick == confirm && tick == release_marks;
                    let key = match tick {
                        _ if tick != confirm || click => None,
                        2 => Some(Key::GamePadEast),
                        _ => Some(Key::Space),
                    };
                    let mouse = |down| {
                        ui.imgui_context()
                            .context_mut()
                            .io_mut()
                            .add_mouse_button_event(imgui::MouseButton::Left, down);
                    };
                    if click {
                        mouse(true);
                    }
                    images.borrow_mut().0.clear();
                    tick_story(&route, dt, key);
                    if click {
                        mouse(false);
                    }
                    check_shot(&route, false);
                    let action = tick < release_action;
                    let visible = confirm < 2 || tick < confirm;
                    let marks = tick < release_marks;
                    let waits = usize::from(action) + 2 * usize::from(marks) + usize::from(visible);
                    assert_eq!(
                        route.director.sce_vm().task_progress(),
                        [(1001, 711, 1, waits)],
                        "{hz} Hz confirm={confirm} tick={tick}"
                    );
                    if tick + 1 < release_action {
                        assert_eq!(actor.active_animation_name(), "j02");
                        assert_eq!(actor.state(), RoleState::PlayingAnimation);
                    } else {
                        assert_eq!(actor.state(), RoleState::Idle);
                    }
                    check_pair(&route, &images.borrow(), hz, tick, marks);
                    check_line(&panel, visible, if tick == 1 { 0. } else { dt });
                }
                if confirm == 1 {
                    // A confirm on the opening tick cannot dismiss the new
                    // page. With a second page, the next press only flips it.
                    panel.0.borrow_mut().more = true;
                    tick_story(&route, dt, Some(Key::Space));
                    assert!(!panel.0.borrow().more);
                    check_line(&panel, true, dt);
                    assert_eq!(route.director.sce_vm().task_progress(), [(1001, 711, 1, 1)]);
                    tick_story(&route, dt, Some(Key::GamePadSouth));
                    check_line(&panel, true, dt);
                    tick_story(&route, dt, Some(Key::GamePadEast));
                    check_line(&panel, false, dt);
                    assert_eq!(route.director.sce_vm().task_progress(), [(1001, 711, 1, 0)]);
                    check_shot(&route, false);
                }
                if confirm >= 2 {
                    check_next_shot(&route, &panel, hz, confirm == 2);
                    eprintln!(
                        "Q01 {hz} Hz confirm={confirm}, PC711→803 at {}, then PC1035",
                        end + 1
                    );
                }
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_opening_action_wait_tracks_its_owner_and_releases_the_clip() {
    use crate::scripting::sce::{
        SceCommand,
        commands::{SceCommandRoleActive, SceCommandRoleEndAction, SceCommandRoleShowAction},
    };
    with_scene_assets(|assets, ui| {
        let dt = 1. / 30.;
        let (route, _panel) = enter_dialogue(assets, ui, dt);
        let manager = &route.manager;
        let player = manager
            .get_resolved_role(route.director.sce_vm().state(), -1)
            .unwrap();
        let controller = RoleController::get_role_controller(player).unwrap();
        let actor = controller.inner::<RoleController>();
        // Exercise the commands alone, without fetching +609 from the VM.
        ui.update(dt, |ui| {
            let mut vm = route.director.sce_vm_mut();
            let state = vm.state_mut();
            let play = |id, repeat| SceCommandRoleShowAction::new(id, "j02".into(), repeat);
            let issue = |cmd: &mut dyn SceCommand, state: &mut _| {
                cmd.initialize(manager.clone(), state);
                cmd.update(manager.clone(), ui, state, dt)
            };
            let before = actor.playback_id();
            assert!(issue(&mut play(-1, 0), state));
            assert!(issue(&mut play(999, 1), state));
            assert!(issue(&mut SceCommandRoleEndAction::new(999), state));
            assert_eq!(actor.playback_id(), before);

            assert!(issue(&mut play(-1, -1), state));
            assert_eq!(actor.repeat_mode(), RoleAnimationRepeatMode::Loop);
            let mut end = SceCommandRoleEndAction::new(-1);
            assert!(!issue(&mut end, state));
            manager.update(dt);
            assert!(end.update(manager.clone(), ui, state, dt));
            assert_eq!(actor.state(), RoleState::Idle);

            // A failed clip request cannot inherit the pending j02 timer.
            assert!(!issue(&mut play(-1, 1), state));
            let mut missing = SceCommandRoleShowAction::new(-1, "missing_clip".into(), 1);
            assert!(!issue(&mut missing, state));
            manager.update(dt);
            assert!(missing.update(manager.clone(), ui, state, dt));

            actor.set_auto_play_idle(false);
            let mut repeat = play(-1, 2);
            assert!(!issue(&mut repeat, state));
            let owner = state.global_state().role_controlled();
            state.global_state_mut().set_role_controlled(1);
            for tick in 1..=101 {
                manager.update(dt);
                assert_eq!(
                    repeat.update(manager.clone(), ui, state, dt),
                    tick == 101,
                    "tick {tick}"
                );
            }
            state.global_state_mut().set_role_controlled(owner);
            assert_eq!(actor.state(), RoleState::AnimationFinished);
            let finished = actor.playback_id();
            for _ in 0..10 {
                manager.update(dt);
            }
            assert_eq!(actor.playback_id(), finished);

            // Re-enabling automatic idle must release a completed pose.
            actor.set_auto_play_idle(true);
            manager.update(dt);
            assert_eq!(actor.state(), RoleState::Idle);

            // A late action must not revive a dismissed actor, wait on a
            // previous clip, or prevent a later, explicit entrance.
            assert!(issue(&mut SceCommandRoleActive::new(-1, 0), state));
            let offstage = actor.playback_id();
            for mode in [-2, -1, 1] {
                assert!(issue(&mut play(-1, mode), state));
                assert!(!actor.is_active());
                assert_eq!(actor.playback_id(), offstage);
            }
            assert!(issue(&mut SceCommandRoleActive::new(-1, 1), state));
            assert!(actor.is_active());
            assert!(!issue(&mut play(-1, 1), state));
            assert_eq!(actor.state(), RoleState::PlayingAnimation);

            // Ordinary playback of the same cached mesh must be able to finish.
            actor.play_anim("j02", RoleAnimationRepeatMode::Repeat(1));
            for _ in 0..60 {
                manager.update(dt);
            }
            assert_eq!(actor.state(), RoleState::Idle);
        });
    });
}

// Replay literal Q01 operands with the same short input-enable marker.
// The missing-NPC case deliberately uses an ID outside the scene roster.
#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_emote_wait_and_missing_role_resume() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        for sound in ["we05", "we06"] {
            assert!(assets.load_snd_data(sound).unwrap().starts_with(b"RIFF"));
        }
        let mut seed = PersistentState::new(slot.app().into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.set_scene_name("Q01".into(), "yn09a".into());
        seed.try_save(1).unwrap();
        let route = Route::load_with_audio(
            slot.app(),
            assets,
            ui,
            "we046",
            Arc::new(AtomicUsize::new(0)),
            Events::default(),
        );
        for (hz, resume) in [(30, 63), (60, 123)] {
            for present in [false, true] {
                let mut sce = assets.load_sce("Q01");
                let code = &mut sce.procs.get_mut(&1001).unwrap().inst;
                *code = code[635..647].to_vec();
                assert_eq!(code[..8], [72, 0, 0, 0, 2, 0, 0, 0]);
                assert_eq!(code[8..], (-1i32).to_le_bytes());
                if !present {
                    code[8..].copy_from_slice(&999i32.to_le_bytes());
                }
                code.extend([27, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
                {
                    let mut vm = route.director.sce_vm_mut();
                    vm.state_mut()
                        .context_mut()
                        .set_sce(Rc::new(sce), "Q01".into());
                    vm.call_proc(1001);
                    vm.global_state_mut().set_adv_input_enabled(false);
                }
                let end = if present { resume } else { 1 };
                for tick in 1..=end {
                    route.tick(1. / hz as f32);
                    let vm = route.director.sce_vm();
                    assert_eq!(
                        vm.script_progress(),
                        (
                            Some(if tick == end { 28 } else { 12 }),
                            usize::from(tick != end - 1),
                            false
                        ),
                        "{hz} Hz tick {tick} present={present}"
                    );
                    assert_eq!(vm.global_state().adv_input_enabled(), tick == end);
                }
                route.settle();
            }
        }
    });
}

// A suspended entry must not prevent its sibling from beginning. Both
// children are submitted by the parent, then start on the next snapshot.
#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn parallel_entry_waits_belong_to_their_own_task() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.set_scene_name("Q01".into(), "yn09a".into());
        seed.try_save(1).unwrap();
        let events = Events::default();
        let route = Route::load_with_audio(
            slot.app(),
            assets,
            ui,
            "we046",
            Arc::new(AtomicUsize::new(0)),
            events.clone(),
        );
        events.0.borrow_mut().clear();
        let mut sce = assets.load_sce("Q01");
        let call = |id: u32| [16u32.to_le_bytes(), id.to_le_bytes()].concat();
        sce.procs.get_mut(&237).unwrap().inst = [call(1511), call(1001)].concat();
        sce.procs.get_mut(&1511).unwrap().inst =
            [1u32.to_le_bytes(), 0.5f32.to_le_bytes()].concat();
        sce.procs.get_mut(&1001).unwrap().inst = [1u32.to_le_bytes(), 0f32.to_le_bytes()].concat();
        {
            let mut vm = route.director.sce_vm_mut();
            vm.state_mut()
                .context_mut()
                .set_sce(Rc::new(sce), "Q01".into());
            vm.call_proc(237);
            vm.global_state_mut().set_adv_input_enabled(false);
        }
        for count in [0, 2, 1, 1, 0] {
            route.tick(0.25);
            let vm = route.director.sce_vm();
            assert_eq!(vm.script_progress().1, count);
            assert!(!vm.global_state().adv_input_enabled());
        }
        route.tick(0.25);
        assert!(!route.director.sce_vm().is_busy());
        assert_eq!(
            *events.0.borrow(),
            [
                (237, true),
                (1511, true),
                (1001, true),
                (237, false),
                (1001, false),
                (1511, false)
            ]
        );
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_opening_pose_handoff() {
    use radiance::comdef::IEntity;

    // Idle is installed during the controller callback. The newly queued
    // mesh should still display its initial geometry at the end of this tick.
    fn check_idle(entity: &ComRc<IEntity>, actor: &RoleController) -> f32 {
        let expected = actor
            .active_animation()
            .inner::<AnimatedMeshComponent>()
            .blend_morph_target(0.);
        let rendering = entity.get_rendering_component().unwrap();
        let objects = rendering.render_objects();
        assert!(!expected.is_empty());
        assert_eq!(objects.len(), expected.len());
        let worst = std::cell::Cell::new(0_f32);
        for (object, pose) in objects.iter().zip(expected) {
            object.as_dyn().update_vertices(&|buffer| {
                assert_eq!(pose.vertices.count(), buffer.count());
                for i in 0..buffer.count() {
                    let delta = Vec3::sub(
                        buffer.position(i).unwrap(),
                        pose.vertices.position(i).unwrap(),
                    );
                    assert!(delta.norm().is_finite());
                    worst.set(worst.get().max(delta.norm()));
                }
            });
        }
        worst.get()
    }

    with_scene_assets(|assets, ui| {
        for hz in [30, 60] {
            for rapid in [true, false] {
                ui.set_texture_resolver(Rc::new(RefCell::new(Images::default())));
                let dt = 1. / hz as f32;
                let (route, _panel) = enter_dialogue(assets, ui, dt);
                let actors = [-1, 1].map(|role| {
                    let entity = route
                        .manager
                        .get_resolved_role(route.director.sce_vm().state(), role)
                        .unwrap();
                    let controller = RoleController::get_role_controller(entity.clone()).unwrap();
                    (entity, controller)
                });
                let mut previous = [String::new(), String::new()];
                let mut checked = Vec::new();
                for tick in 1..=hz * 12 {
                    // Six taps per second vs. two isolated confirmations.
                    let press = if rapid {
                        tick % (hz / 6) == 2
                    } else {
                        tick == 3 * hz || tick == 6 * hz
                    };
                    tick_story(&route, dt, press.then_some(Key::GamePadEast));
                    for (i, (entity, ctrl)) in actors.iter().enumerate() {
                        let actor = ctrl.inner::<RoleController>();
                        let name = actor.active_animation_name();
                        let from = std::mem::replace(&mut previous[i], name.clone());
                        if from.is_empty() || from == name || actor.state() != RoleState::Idle {
                            continue;
                        }
                        let error = check_idle(entity, actor);
                        let model = actor.model_name();
                        eprintln!(
                            "{hz} Hz rapid={rapid} tick={tick} {model}/{from}->{name} max={error}"
                        );
                        assert!(error < 0.001, "{model}/{from} overwrote {name} by {error}");
                        checked.push((model, from));
                    }
                }
                assert!(checked.contains(&("101".into(), "j02".into())));
                assert!(checked.contains(&("101".into(), "j05".into())));
                if rapid {
                    assert!(checked.contains(&("104".into(), "j05".into())));
                }
            }
        }
    });
}
