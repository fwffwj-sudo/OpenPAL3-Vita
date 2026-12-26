//! Run both shipped procedures through their callers, with real load and scene ticks.
use super::*;

#[derive(Default, Clone)]
struct Calls(Rc<RefCell<Vec<(String, u32)>>>);
impl SceProcHooks for Calls {
    fn proc_begin(&self, name: &str, id: u32, _: &mut GlobalState) {
        self.0.borrow_mut().push((name.to_ascii_uppercase(), id));
    }
    fn proc_end(&self, _: &str, _: u32, _: &mut GlobalState) {}
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_dock_camera_motion_and_waits() {
    with_scene_assets(|assets, ui| {
        for hz in [30, 60] {
            check_arrival(assets, ui, hz);
            check_departure(assets, ui, hz);
        }
    });
}

struct Voyage {
    route: Route,
    calls: Calls,
    plays: Arc<AtomicUsize>,
    _slot: TestSlot,
}

impl Voyage {
    fn start(
        assets: &Rc<AssetManager>,
        ui: &Rc<UiManager>,
        map: &str,
        sub: &str,
        story: i32,
        caller: u32,
    ) -> Self {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.set_scene_name(map.into(), sub.into());
        seed.set_global(-32768, story);
        if map == "Q05" {
            // Start inside NAV (121,25), the boarding party's meeting point.
            seed.set_position(Vec3::new(652.7793, -0.00014, -3186.531));
        }
        seed.try_save(1).unwrap();
        let calls = Calls::default();
        let plays = Arc::new(AtomicUsize::new(0));
        let route = Route::load_with_audio(
            slot.app(),
            assets,
            ui,
            "wc017",
            plays.clone(),
            calls.clone(),
        );
        route.director.sce_vm_mut().call_proc(caller);
        Self {
            route,
            calls,
            plays,
            _slot: slot,
        }
    }

    fn verify(&self, expected: &[(&str, u32)], story: i32, landing: Vec3) {
        let calls = self.calls.0.borrow();
        assert_eq!(
            calls
                .iter()
                .map(|(name, id)| (name.as_str(), *id))
                .collect::<Vec<_>>(),
            expected
        );
        let vm = self.route.director.sce_vm();
        assert_eq!(
            vm.global_state().persistent_state().get_global(-32768),
            Some(story)
        );
        assert!(vm.global_state().adv_input_enabled());
        assert_eq!(vm.state().curtain(), 0.);
        assert!(!vm.script_progress().2);
        let role = self.route.director.controlled_role_position().unwrap();
        assert!(
            Vec3::sub(&role, &landing).norm() < 0.01,
            "landed at {role:?}"
        );
    }
}

fn check_arrival(assets: &Rc<AssetManager>, ui: &Rc<UiManager>, hz: usize) {
    let voyage = Voyage::start(assets, ui, "M04", "1", 20800, 1001);
    let route = &voyage.route;
    // Counts start on the first executable tick of the child, not on
    // submission. The final walk uses the actual scene and role controller.
    let ticks = if hz == 30 {
        [1, 79, 87, 216, 293, 371, 464, 533, 541]
    } else {
        [1, 154, 168, 423, 575, 728, 911, 1046, 1060]
    };
    let mut start = None;
    let mut last = None;
    let mut waits = Vec::new();
    let mut followed = 0;
    for frame in 1..=hz * 40 {
        route.tick(1. / hz as f32);
        let vm = route.director.sce_vm();
        let ctx = vm.state().context();
        if !ctx.sce_name().eq_ignore_ascii_case("q03") {
            continue;
        }
        let (pc, count, focus) = vm.script_progress();
        if ctx.current_proc_id() == Some(1001) {
            assert_eq!((pc, count), (Some(0), 0));
            assert_eq!(
                waits,
                [100, 108, 172, 176, 208, 228, 236, 272, 292]
                    .into_iter()
                    .zip(ticks)
                    .collect::<Vec<_>>()
            );
            assert_eq!(followed, if hz == 30 { 513 } else { 1010 });
            assert_eq!(voyage.plays.load(Ordering::Relaxed), 1);
            voyage.verify(
                &[("M04", 1001), ("Q03", 1501), ("Q03", 1601), ("Q03", 1001)],
                20900,
                Vec3::new(1511.8733, 2.1985, 1019.3638),
            );
            eprintln!("Q03 {hz} Hz reached 1001 on frame {frame}, followed {followed} frames");
            return;
        }
        if ctx.current_proc_id() != Some(1601) || pc == Some(0) {
            continue;
        }
        let tick = frame - *start.get_or_insert(frame) + 1;
        assert_eq!(focus, tick >= ticks[2]);
        followed += usize::from(focus);
        assert_eq!(voyage.plays.load(Ordering::Relaxed), usize::from(focus));
        if pc == last || count == 0 {
            continue;
        }
        last = pc;
        let pc = pc.unwrap();
        waits.push((pc, tick));
        // Both scripts returned to sequential mode, each with its own fade.
        if pc == 100 {
            assert_eq!(vm.task_progress(), [(1001, 84, 1, 1), (1601, 100, 1, 1)]);
        }
        // The caller's fade and the child's fade run together.
        assert_eq!(count, if pc == 100 { 2 } else { 1 });
        let boat = route
            .manager
            .scn_scene()
            .unwrap()
            .inner::<ScnScene>()
            .get_root_object(59)
            .unwrap();
        assert!(boat.visible());
        let pos = boat.transform().borrow().position();
        let eye = route
            .manager
            .scene()
            .unwrap()
            .camera()
            .transform()
            .position();
        match pc {
            108 => {
                assert!((pos.x - 1080.112).abs() < 0.01 && (pos.z - 1858.77).abs() < 0.01);
                assert_eq!(vm.state().curtain(), 0.);
            }
            172 => {
                let expected = if hz == 30 {
                    Vec3::new(1008.78, 929.21, 3704.14)
                } else {
                    Vec3::new(1006.54, 936.97, 3678.76)
                };
                assert!(Vec3::sub(&eye, &expected).norm() < 0.05);
            }
            176 => assert!((1350.0..1370.0).contains(&pos.x)),
            208 => assert_eq!(vm.state().curtain(), 1.),
            228 => assert!((pos.x - 1580.112).abs() < 0.01 && (pos.z - 1358.77).abs() < 0.01),
            236 => {
                let expected = if hz == 30 {
                    Vec3::new(2768.30, 551.61, 2220.02)
                } else {
                    Vec3::new(2766.71, 552.69, 2221.16)
                };
                // Initial bob phase varies with the scene entry tick.
                assert!(Vec3::sub(&eye, &expected).norm() < 1.);
            }
            _ => {}
        }
    }
    panic!("M04 to Q03 timed out at {waits:?}");
}

fn check_departure(assets: &Rc<AssetManager>, ui: &Rc<UiManager>, hz: usize) {
    let voyage = Voyage::start(assets, ui, "Q05", "Q05", 60900, 1009);
    let route = &voyage.route;
    let boat = route
        .manager
        .scn_scene()
        .unwrap()
        .inner::<ScnScene>()
        .get_root_object(60)
        .unwrap();
    let mut departure = None;
    let mut arrival = None;
    let mut switched = None;
    let mut waits = Vec::new();
    let mut landing = Vec::new();
    let mut last = None;
    for frame in 1..=hz * 90 {
        // Advance the single-page dialogue and choose to travel in 1009.
        if route.director.sce_vm().state().context().current_proc_id() == Some(1009)
            && frame % 4 == 1
        {
            route.input.borrow().tap(Key::Space);
            route.input.borrow().tap(Key::Num1);
        }
        route.tick(1. / hz as f32);
        route.input.borrow().end_frame();
        let vm = route.director.sce_vm();
        let ctx = vm.state().context();
        let (pc, count, focus) = vm.script_progress();
        let plays = voyage.plays.load(Ordering::Relaxed);
        // Q05 runs 251 and 37 in the same batch. There is no rendered tick
        // with an object target, even though the boat keeps moving.
        assert!(!focus);
        let x = boat.transform().borrow().position().x;
        if let Some(stopped) = switched {
            assert_eq!(x, stopped);
        } else if vm.is_loading() {
            let expected = if hz == 30 { 295.596 } else { 303.114 };
            assert!((x - expected).abs() < 0.01);
            assert_eq!(frame - departure.unwrap(), if hz == 30 { 154 } else { 304 });
            assert_eq!(vm.state().curtain(), 1.);
            switched = Some(x);
        }
        if ctx.current_proc_id() == Some(1602) && pc == Some(184) {
            assert_eq!(vm.state().run_mode(), 1);
            assert!(boat.visible());
            assert_eq!(plays, 1);
            let elapsed = frame - *departure.get_or_insert(frame);
            if last != Some((pc, count)) {
                waits.push((elapsed, count));
            }
        }
        if ctx.current_proc_id() == Some(1601)
            && ctx.sce_name().eq_ignore_ascii_case("q09")
            && pc >= Some(176)
        {
            assert_eq!(vm.state().run_mode(), 1);
            assert_eq!(plays, 2);
            let elapsed = frame - *arrival.get_or_insert(frame);
            if last != Some((pc, count)) && count > 0 {
                landing.push((pc.unwrap(), elapsed));
            }
        }
        last = Some((pc, count));
        if !vm.is_busy() {
            assert!(switched.is_some());
            let offsets = if hz == 30 {
                [0, 31, 77, 152, 153]
            } else {
                [0, 62, 152, 301, 303]
            };
            assert_eq!(
                waits,
                offsets.into_iter().zip((0..=4).rev()).collect::<Vec<_>>()
            );
            let ticks = if hz == 30 {
                [0, 183, 336, 413, 445, 523, 555, 563]
            } else {
                [0, 362, 664, 816, 879, 1032, 1095, 1109]
            };
            assert_eq!(
                landing,
                [176, 184, 188, 196, 228, 236, 284, 304]
                    .into_iter()
                    .zip(ticks)
                    .collect::<Vec<_>>()
            );
            assert_eq!(plays, 2);
            voyage.verify(
                &[
                    ("Q05", 1501),
                    ("Q05", 1009),
                    ("Q05", 1602),
                    ("Q09", 1507),
                    ("Q09", 1601),
                ],
                70100,
                Vec3::new(963.95, 0.12137, 1536.092),
            );
            eprintln!(
                "Q05 to Q09 {hz} Hz returned control on frame {frame}, departure x={x}, waits={waits:?}"
            );
            return;
        }
    }
    panic!("Q05 to Q09 timed out at {waits:?}, {landing:?}");
}
