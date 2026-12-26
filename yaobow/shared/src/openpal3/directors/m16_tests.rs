//! Stand on an actual M16 lift, then use the field input and shipped scripts.
//! Commands 63 and 21 must finish before the target position is checked.
use super::*;

#[derive(Clone, Default)]
struct Trace(Rc<RefCell<Vec<u32>>>);
impl SceProcHooks for Trace {
    fn proc_begin(&self, name: &str, id: u32, _: &mut GlobalState) {
        assert!(name.eq_ignore_ascii_case("M16"));
        self.0.borrow_mut().push(id);
    }
    fn proc_end(&self, _: &str, _: u32, _: &mut GlobalState) {}
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m16_lift_input_and_scene_transfers() {
    with_scene_assets(|assets, ui| {
        // A point 20 units east of the platform origin, the same input
        // used to step the PC jump, landing, approach and lift queues.
        for (block, start, jump, pid, dest, cell, closed) in [
            (
                "3",
                [-1022.59717, 519.1441, 69.26526],
                true,
                102,
                "1",
                (66., 155.),
                false,
            ),
            (
                "4",
                [496.18933, 90.581375, -100.62659],
                true,
                106,
                "2",
                (223., 143.),
                false,
            ),
            (
                "4",
                [496.18933, 90.581375, -100.62659],
                true,
                106,
                "2",
                (223., 143.),
                true,
            ),
            (
                "5",
                [-773.40234, 77.26912, 42.71094],
                true,
                108,
                "3",
                (63., 106.),
                false,
            ),
            (
                "1",
                [-924.25488, 490.36804, 85.411865],
                false,
                101,
                "3",
                (63., 106.),
                false,
            ),
            (
                "2",
                [1083.6051, 535.31073, 25.39746],
                false,
                105,
                "4",
                (139., 102.),
                false,
            ),
            (
                "3",
                [-1022.59717, 519.1441, 69.26526],
                false,
                107,
                "5",
                (41., 92.),
                false,
            ),
        ] {
            let slot = TestSlot::new();
            let mut seed = PersistentState::new(slot.app().into());
            seed.stats_mut().fill_all_resources(&assets.stats_data());
            seed.set_scene_name("M16".into(), block.into());
            seed.set_position(Vec3::new(start[0], start[1], start[2]));
            if closed {
                let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
                manager.push_scene(assets.load_scn("M16", "4"));
                let component = manager.scn_scene().unwrap();
                component.inner::<ScnScene>().snapshot_mechanisms(&mut seed);
                manager.pop_scene();
                let mut states = seed.mechanism_states("M16", "4").unwrap().clone();
                states.get_mut(&22).unwrap().switched = 1;
                seed.set_mechanism_states("M16", "4", states);
            }
            seed.try_save(1).unwrap();
            let trace = Trace::default();
            let route = Route::load_with_audio(
                slot.app(),
                assets,
                ui,
                "wg005",
                Arc::default(),
                trace.clone(),
            );
            let initial = route.manager.scn_scene().unwrap();
            let scene = initial.inner::<ScnScene>();
            let dt = 1. / 30.;
            if jump {
                route.input.borrow().tap(Key::GamePadNorth);
                route.tick(dt);
                route.input.borrow().end_frame();
                assert!(
                    route.director.props.borrow().field_jump.is_some(),
                    "no lift jump on M16/{block}"
                );
            }
            let mut tick = 0;
            while !scene.mechanism_input_locked() {
                assert!(tick < 150, "no M16/{block} lift for {pid}");
                assert!(!route.director.sce_vm().is_busy());
                route.tick(dt);
                tick += 1;
            }
            assert_eq!(tick < 100, jump);
            // _m16_2 is the entry script, both for a loaded slot and for 106.
            let mut expected = if block == "2" { vec![1502] } else { vec![] };
            assert_eq!(*trace.0.borrow(), expected);
            for i in 1..=98 {
                assert!(scene.mechanism_input_locked(), "{block} {pid} {i}");
                assert!(!route.director.can_save_here());
                assert!(!route.director.sce_vm().is_busy());
                route.tick(dt);
            }
            assert!(!scene.mechanism_input_locked());
            expected.push(pid);
            assert_eq!(*trace.0.borrow(), expected);
            route.settle();
            let new_scene = route.manager.scn_scene().unwrap();
            let new_scene = new_scene.inner::<ScnScene>();
            assert!(new_scene.name().eq_ignore_ascii_case("M16"));
            assert_eq!(new_scene.sub_name(), dest);
            let pos = route.director.controlled_role_position().unwrap();
            let (x, z) = new_scene.scene_coord_to_nav_coord(0, &pos);
            assert!(
                (x - cell.0).abs() < 0.01 && (z - cell.1).abs() < 0.01,
                "{pid} at ({x},{z})"
            );
            eprintln!("M16/{block} => {dest}: {:?} at ({x},{z})", trace.0.borrow());
            if dest == "2" {
                expected.push(1502);
                assert_eq!(new_scene.get_root_object(6).unwrap().visible(), !closed);
                assert_eq!(new_scene.get_root_object(27).unwrap().visible(), closed);
            }
            assert_eq!(*trace.0.borrow(), expected);
            assert!(!new_scene.mechanism_input_locked());
        }
    });
}
