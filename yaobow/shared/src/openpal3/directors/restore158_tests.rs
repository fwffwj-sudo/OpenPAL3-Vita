//! PAL3 ObjNotLoad (158). Exercise the shipped instruction sequences through
//! LoadScene (63) in isolation and via the doors and linked plates below.
use super::*;

// SCE, procedure, byte offset of the first 158, target CPK and block,
// excluded SCN IDs in script order, and an unlisted control object.
type Case = (
    &'static str,
    u32,
    u32,
    &'static str,
    &'static str,
    &'static [u16],
    u16,
);
const CASES: &[Case] = &[
    ("M15", 105, 0, "M15", "c", &[3, 10, 14], 9),
    ("M15", 107, 44, "M15", "c1", &[7, 37, 22, 23, 31, 35], 8),
    ("M15", 108, 44, "M15", "a", &[4], 6),
    ("M15", 109, 44, "M15", "c", &[10, 14], 9),
    ("M15", 110, 44, "M15", "b", &[14, 16], 5),
    ("M15", 111, 44, "M15", "d", &[17, 22], 6),
    ("M15", 112, 44, "M15", "c", &[10, 14], 9),
    ("M15", 114, 44, "M15", "d", &[17, 22], 6),
    ("M15", 115, 44, "M15", "c1", &[7, 37, 22, 23, 31, 35], 8),
    ("M15", 116, 44, "M15", "a1", &[13, 19], 5),
    ("M15", 117, 44, "M15", "d1", &[4, 7, 16, 19], 3),
    ("M15", 118, 44, "M15", "a1", &[13, 19], 5),
    ("M15", 119, 44, "M15", "c1", &[22, 23, 31, 35], 8),
    ("M15", 121, 8, "M15", "a1", &[13, 19], 5),
    ("M17", 171, 0, "M17", "2", &[2, 3, 4, 5], 1),
    ("M17", 176, 0, "M17", "4", &[1, 2], 6),
    ("M17", 180, 0, "M17", "6", &[3, 5, 6, 7, 8, 9, 10], 12),
    (
        "M17",
        182,
        0,
        "M17",
        "7",
        &[
            3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
            26, 27,
        ],
        28,
    ),
    ("M19", 105, 0, "M19", "3", &[2, 3, 4, 5, 6], 13),
    ("M20", 105, 0, "M20", "3", &[8, 32], 11),
    ("M20", 111, 0, "M20", "4", &[7], 9),
    ("M20", 115, 0, "M20", "4", &[7], 9),
    ("M20", 116, 0, "M20", "3", &[9], 11),
    ("M23", 101, 0, "M23", "2", &[3, 4, 5], 9),
    ("M23", 103, 0, "M23", "3", &[1, 2, 3, 4, 5], 6),
    ("M23", 107, 0, "M23", "5", &[1], 4),
    ("Q05", 503, 0, "Q05", "n02", &[5], 4),
    ("Q11", 2041, 70, "M19", "1", &[2, 3, 4, 5], 7),
    ("Q14", 2047, 202, "M20", "1", &[3, 4, 5, 25], 12),
];

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_obj_not_load_filters_one_restore_across_all_pal3_callers() {
    with_scene_assets(|assets, ui| {
        let mut tested_states = 0;
        for &case in CASES {
            tested_states += check_restore(assets, ui, case);
        }
        assert_eq!(CASES.len(), 29);
        assert_eq!(CASES.iter().map(|c| c.5.len()).sum::<usize>(), 106);
        // Types 17, 25 and 40 have entity visibility but no MechanismState.
        assert_eq!(tested_states, 73);
    });
}

fn restore_fixture(
    assets: &Rc<AssetManager>,
    case: Case,
    app: &str,
) -> (PersistentState, PersistentState, usize) {
    let (_, _, _, map, block, skip, control) = case;
    assert!(!skip.contains(&control));
    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    let mut fresh = PersistentState::new("restore158".into());
    manager.push_scene(assets.load_scn(map, block));
    manager
        .scn_scene()
        .unwrap()
        .inner::<ScnScene>()
        .snapshot_mechanisms(&mut fresh);
    manager.pop_scene();

    // Give each selected object an old state distinguishable from the SCN.
    // Also corrupt the control, so ignoring the entire save cannot pass.
    let mut visible = fresh.object_visibility(map, block).unwrap().clone();
    let mut states = fresh.mechanism_states(map, block).unwrap().clone();
    let ids = || skip.iter().copied().chain([control]);
    for id in ids() {
        let value = visible
            .get_mut(&id)
            .unwrap_or_else(|| panic!("missing object {id}"));
        *value = !*value;
        if let Some(state) = states.get_mut(&id) {
            assert_ne!(state.remaining, 0);
            state.remaining = 0;
            state.switched ^= 1;
        }
    }
    assert!(states.contains_key(&control));
    let tested = skip.iter().filter(|&&id| states.contains_key(&id)).count();
    let mut saved = PersistentState::new(app.into());
    saved.set_object_visibility(map, block, visible);
    saved.set_mechanism_states(map, block, states);
    (fresh, saved, tested)
}

fn verify_live(scene: &ScnScene, case: Case, fresh: &PersistentState, filtered: bool) {
    let (_, _, _, map, block, skip, control) = case;
    let ids = || skip.iter().copied().chain([control]);
    let mut live = PersistentState::new("restore158".into());
    scene.snapshot_mechanisms(&mut live);
    for id in ids() {
        let excluded = filtered && id != control;
        let default_visible = fresh.object_visibility(map, block).unwrap()[&id];
        assert_eq!(
            live.object_visibility(map, block).unwrap()[&id],
            if excluded {
                default_visible
            } else {
                !default_visible
            },
            "visibility of {id} (filtered={filtered})"
        );
        if let Some(default) = fresh.mechanism_states(map, block).unwrap().get(&id) {
            let actual = &live.mechanism_states(map, block).unwrap()[&id];
            let expected = if excluded {
                (default.remaining, default.switched)
            } else {
                (0, default.switched ^ 1)
            };
            assert_eq!(
                (actual.remaining, actual.switched),
                expected,
                "object {id} (filtered={filtered})"
            );
        }
    }
}

fn check_restore(assets: &Rc<AssetManager>, ui: &Rc<UiManager>, case: Case) -> usize {
    let (source, proc_id, first, map, block, skip, _) = case;
    eprintln!("ObjNotLoad {source}/{proc_id} at {first} -> {map}/{block}");
    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    let (fresh, saved, tested) = restore_fixture(assets, case, "restore158");
    let audio = Rc::new(MatchingAudio {
        wav: Arc::new(vec![]),
        plays: Arc::new(AtomicUsize::new(0)),
    });
    let global = GlobalState::new(assets.clone(), audio.clone(), Rc::new(RefCell::new(saved)));
    let vm = RefCell::new(SceVm::new(
        audio,
        Rc::new(RefCell::new(IdleInput)),
        ui.clone(),
        manager.clone(),
        assets.load_sce(source),
        source.into(),
        assets.clone(),
        global,
        None,
        ComRc::from_object(Dialog),
        ComRc::from_object(Hud::default()),
    ));

    // All 29 segments are N * 158, one mode change, then 63. Run the second
    // load without any exclusions, preserving the same VM and old records.
    let load = first + 8 * (skip.len() as u32 + 1);
    for start in [first, load] {
        {
            let mut vm = vm.borrow_mut();
            if start == load {
                vm.state_mut()
                    .context_mut()
                    .set_sce(Rc::new(assets.load_sce(source)), source.into());
            }
            // PAL3 resumes the script on the same tick as 63 completes.
            // Isolate the restore sequence. In particular, an outstanding
            // FadeIn would delay the next, deliberately immediate 63.
            // Filtered commands are zero-duration Idles. Drain those in
            // this tick while keeping the staged loader and restore intact.
            vm.state_mut().set_fast_forward(true);
            let mut loaded = false;
            vm.state_mut().context_mut().command_filter = Some(Box::new(move |op, _| {
                if loaded {
                    return false;
                }
                assert!(matches!(op, 158 | 2 | 63), "unexpected opcode {op}");
                loaded = op == 63;
                true
            }));
            vm.call_proc(proc_id);
            vm.state_mut().context_mut().jump_to(start);
        }
        for frame in 0..1200 {
            ui.update(1. / 30., |_| {
                assert!(vm.borrow_mut().update(1. / 30.).is_none());
            });
            if frame == 0 {
                assert!(vm.borrow().is_loading(), "{source}/{proc_id}+{start}");
            } else if !vm.borrow().is_loading() {
                break;
            }
        }
        assert!(!vm.borrow().is_loading());
        let component = manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        assert!(scene.name().eq_ignore_ascii_case(map));
        assert_eq!(scene.sub_name(), block);
        verify_live(scene, case, &fresh, start == first);
        // No departure snapshot. The second load must reuse the old records.
        manager.pop_scene();
    }
    tested
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_obj_not_load_walks_through_m15_and_m17_doors() {
    with_scene_assets(|assets, ui| {
        // Start two cells outside each door. Only stick input starts the SCE.
        for (map, from, pid, entry_layer, start, goal, layer, landing) in [
            ("M15", "2", 105, 0, (23, 163), (21, 163), 1, (15., 105.)),
            ("M17", "1", 171, 0, (28, 24), (26, 24), 0, (72., 92.)),
            ("M17", "3", 176, 1, (91, 88), (89, 88), 0, (118., 106.)),
            ("M17", "5", 180, 0, (84, 74), (82, 74), 0, (98., 116.)),
            ("M17", "6", 182, 0, (191, 78), (191, 80), 0, (262., 137.)),
        ] {
            let block = CASES.iter().find(|c| (c.0, c.1) == (map, pid)).unwrap().4;
            walk_through(
                assets,
                ui,
                (map, from, entry_layer, start),
                goal,
                pid,
                (block, layer, landing),
                None,
            );
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m15_linked_plate_doors() {
    with_scene_assets(|assets, ui| {
        // Use only stick input. Start up to two cells away: interpolated
        // NAV centers can already lie inside the fixed 12-unit trigger cells.
        // The SCE on the *linked switch* controls the destination and layer.
        #[rustfmt::skip]
        // The last two numbers come from the original object queue
        // given the same world entry point, at 30 and 60 Hz respectively.
        let doors = [
            ("a", 107, 0, (17,83), (17,82), "c1", 1, (16.,15.), [158, 314]),
            ("c1", 108, 1, (17,12), (17,11), "a", 0, (16.,76.), [159, 315]),
            ("b", 109, 0, (47,12), (47,11), "c", 1, (45.,16.), [159, 316]),
            ("c", 110, 1, (44,19), (44,20), "b", 0, (46.,15.), [161, 319]),
            ("c", 111, 0, (48,15), (49,15), "d", 0, (105.,46.), [161, 320]),
            ("d", 112, 0, (104,42), (104,41), "c", 0, (45.,16.), [161, 319]),
            ("d", 113, 0, (144,74), (142,74), "b1", 0, (16.,75.), [161, 319]),
            ("b1", 114, 0, (12,77), (11,77), "d", 0, (135.,76.), [158, 314]),
            ("a1", 115, 0, (14,12), (14,11), "c1", 1, (16.,16.), [160, 317]),
            ("c1", 116, 1, (15,18), (15,19), "a1", 0, (16.,15.), [162, 322]),
            ("a1", 117, 0, (12,47), (11,47), "d1", 0, (106.,46.), [159, 315]),
            ("d1", 118, 0, (103,47), (101,47), "a1", 0, (15.,45.), [159, 315]),
            ("b1", 119, 0, (47,84), (47,82), "c1", 1, (47.,107.), [159, 315]),
            ("c1", 120, 1, (44,115), (44,113), "b1", 0, (46.,76.), [161, 320]),
        ];
        for (from, pid, entry_layer, start, goal, block, layer, landing, times) in doors {
            for timing in [30, 60].into_iter().zip(times) {
                walk_through(
                    assets,
                    ui,
                    ("M15", from, entry_layer, start),
                    goal,
                    pid,
                    (block, layer, landing),
                    Some(timing),
                );
            }
        }
    });
}

type Entry<'a> = (&'a str, &'a str, usize, (i32, i32));

fn seed_at(
    assets: &Rc<AssetManager>,
    seed: &mut PersistentState,
    (map, from, entry_layer, start): Entry<'_>,
) {
    seed.stats_mut().fill_all_resources(&assets.stats_data());
    seed.set_scene_name(map.into(), from.into());
    seed.set_nav_layer(entry_layer);
    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    manager.push_scene(assets.load_scn(map, from));
    let pos = manager
        .scn_scene()
        .unwrap()
        .inner::<ScnScene>()
        .nav_coord_to_scene_coord(entry_layer, start.0 as f32 + 0.5, start.1 as f32 + 0.5);
    manager.pop_scene();
    seed.set_position(pos);
    seed.try_save(1).unwrap();
}

fn walk_through(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    entry: Entry<'_>,
    goal: (i32, i32),
    pid: u32,
    (block, layer, landing): (&str, usize, (f32, f32)),
    timing: Option<(usize, usize)>,
) {
    let (map, from, _, _) = entry;
    let plate_hz = timing.map(|(hz, _)| hz);
    let case = CASES.iter().copied().find(|c| (c.0, c.1) == (map, pid));
    let slot = TestSlot::new();
    let (fresh, mut seed) = if let Some(case) = case {
        assert_eq!(case.4, block);
        let (fresh, seed, _) = restore_fixture(assets, case, slot.app());
        (Some((case, fresh)), seed)
    } else {
        assert!(matches!(pid, 113 | 120));
        (None, PersistentState::new(slot.app().into()))
    };
    eprintln!("Walking {map}/{from} -> {pid} -> {block} at {plate_hz:?}");
    let plays = Arc::new(AtomicUsize::new(0));
    seed_at(assets, &mut seed, entry);
    let calls = Entrances::default();
    let route = Route::load_with_audio(
        slot.app(),
        assets,
        ui,
        if plate_hz.is_some() { "wg004" } else { "wg005" },
        plays.clone(),
        calls.clone(),
    );
    // Loading a save can run the authored _map_block procedure first.
    let before = calls.0.borrow().len();
    assert!(!calls.0.borrow().contains(&pid));
    let component = route.manager.scn_scene().unwrap();
    assert_eq!(component.inner::<ScnScene>().sub_name(), from);
    assert!(
        !component.inner::<ScnScene>().mechanism_input_locked(),
        "{map}/{from} started {pid} on load"
    );
    if let Some((hz, expected)) = timing {
        assert_eq!(plays.load(Ordering::Relaxed), 0);
        assert_eq!(
            route.walk_at(goal, hz),
            expected,
            "{map}/{from} -> {pid} at {hz} Hz"
        );
        assert_eq!(plays.load(Ordering::Relaxed), 1);
    } else {
        route.walk(goal);
    }
    let calls = calls.0.borrow();
    eprintln!("SCE calls {calls:?}");
    assert_eq!(calls.get(before), Some(&pid));
    assert_eq!(calls.iter().filter(|&&id| id == pid).count(), 1);
    let component = route.manager.scn_scene().unwrap();
    let scene = component.inner::<ScnScene>();
    assert_eq!(scene.sub_name(), block);
    let vm = route.director.sce_vm();
    assert_eq!(vm.global_state().persistent_state().nav_layer(), layer);
    let pos = route.director.controlled_role_position().unwrap();
    if (map, pid) == ("M17", 171) {
        // The script scale puts (72,92) in a wall. The player must land
        // at the centre of the exact requested cell on the 12-unit grid.
        assert_eq!(landing, (72., 92.));
        let scripted = scene.nav_coord_to_scene_coord(layer, landing.0, landing.1);
        assert_eq!(scene.get_distance_to_border_by_scene_coord(layer, &scripted), 0.);
        assert_eq!(scene.get_distance_to_border_by_scene_coord(layer, &pos), 2.);
        let origin = scene.nav_min_coord(layer);
        assert!((pos.x - origin.x - 72.5 * 12.).abs() < 0.01);
        assert!((pos.z - origin.z - 92.5 * 12.).abs() < 0.01);
    } else {
        let (x, z) = scene.scene_coord_to_nav_coord(layer, &pos);
        assert!(
            (x - landing.0).abs() < 0.01 && (z - landing.1).abs() < 0.01,
            "{x} {z}"
        );
    }
    if let Some((case, fresh)) = fresh {
        verify_live(scene, case, &fresh, true);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m19_lifts_wait_for_camera_and_survive_reload() {
    with_scene_assets(|assets, ui| {
        // Contact, arrival and follow at the interpolated desktop entry
        // coordinates replayed through PAL3 411f60, 420b40 and 420150.
        #[rustfmt::skip]
        let cases = [
            (7,3,(32,32),(32,31),[(69,194,255),(136,385,506)]),
            (8,4,(9,205),(10,205),[(71,190,251),(139,376,497)]),
            (9,5,(113,186),(112,186),[(70,193,254),(137,383,504)]),
            (10,6,(166,167),(167,167),[(72,198,259),(141,392,513)]),
        ];
        for (id, target, start, goal, times) in cases {
            for (hz, expected) in [30, 60].into_iter().zip(times) {
                let slot = TestSlot::new();
                let mut seed = PersistentState::new(slot.app().into());
                seed_at(assets, &mut seed, ("M19", "2", 0, start));
                let plays = Arc::new(AtomicUsize::new(0));
                let calls = Entrances::default();
                let load = || {
                    Route::load_with_audio(
                        slot.app(),
                        assets,
                        ui,
                        "wg005",
                        plays.clone(),
                        calls.clone(),
                    )
                };
                let route = load();
                let before = calls.0.borrow().len();
                let component = route.manager.scn_scene().unwrap();
                let scene = component.inner::<ScnScene>();
                let xyz = |s: &ScnScene, id: i32| {
                    s.get_root_object(id)
                        .unwrap()
                        .transform()
                        .borrow()
                        .position()
                };
                assert!(!scene.mechanism_input_locked());
                let plate = xyz(scene, id);
                let origin = xyz(scene, target);
                let pos = route.director.controlled_role_position().unwrap();
                let dest =
                    scene.nav_coord_to_scene_coord(0, goal.0 as f32 + 0.5, goal.1 as f32 + 0.5);
                let (dx, dz) = (dest.x - pos.x, dest.z - pos.z);
                assert_eq!(plays.load(Ordering::Relaxed), 0);
                route.step_toward(dx, dz, dx.hypot(dz));
                let actual = route.director.controlled_role_position().unwrap();
                eprintln!("M19 {id} {hz} {pos:?} -> {actual:?}");
                assert!(scene.mechanism_input_locked());
                let mut frames = 0;
                let mut focused = None;
                let mut arrived = None;
                let dt = 1. / hz as f32;
                route.input.borrow().set_axis(Axis::LeftStickX, -1.);
                while scene.mechanism_input_locked() {
                    assert!(!route.director.can_save_here());
                    assert!(frames < 12 * hz);
                    route.tick(dt);
                    frames += 1;
                    if let Some(focus) = scene.platform_camera_target() {
                        focused.get_or_insert(frames);
                        assert_eq!((focus.x, focus.y, focus.z), (origin.x, -22., origin.z));
                    } else if focused.is_some() {
                        assert!(!scene.mechanism_input_locked());
                    }
                    assert_eq!(
                        plays.load(Ordering::Relaxed),
                        usize::from(focused.is_some())
                    );
                    if xyz(scene, target).y == -22. {
                        arrived.get_or_insert(frames);
                    }
                }
                route.input.borrow().clear_axis(Axis::LeftStickX);
                assert_eq!(calls.0.borrow().len(), before);
                assert!(scene.platform_camera_target().is_none());
                let end = route.director.controlled_role_position().unwrap();
                assert_eq!((end.x, end.z), (plate.x, plate.z));
                assert_eq!(end.y, plate.y - 4.);
                assert_eq!(frames - arrived.unwrap(), 2 * hz + 1);
                eprintln!("M19 {id} {hz} sound {focused:?} arrival {arrived:?} follow {frames}");
                assert_eq!((focused.unwrap(), arrived.unwrap(), frames), expected);
                // An isolated test slot permits a round-trip without needing
                // this particular plate to overlap a save point.
                scene.snapshot_mechanisms(&mut seed);
                seed.set_position(end);
                seed.try_save(1).unwrap();
                drop(route);
                let loaded = load();
                let component = loaded.manager.scn_scene().unwrap();
                let scene = component.inner::<ScnScene>();
                for _ in 0..hz {
                    loaded.tick(dt);
                }
                assert!(!scene.mechanism_input_locked());
                assert!(scene.platform_camera_target().is_none());
                assert_eq!(xyz(scene, id).y, plate.y - 5.);
                assert_eq!(xyz(scene, target).y, -22.);
                assert_eq!(plays.load(Ordering::Relaxed), 1);
            }
        }
    });
}
