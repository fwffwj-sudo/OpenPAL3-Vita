use super::*;
use crate::openpal3::comdef::IScnSceneComponent;

// PC 421d10, one mask per z row, least significant bit at min_x.
// Counts alone miss equal-area shifts and holes at rotated edges.
pub(super) fn native_cells(
    map: &str,
    block: &str,
    id: u16,
) -> std::collections::BTreeSet<(i32, i32)> {
    #[rustfmt::skip]
    let (min_x, min_z, rows): (i32, i32, &[u16]) = match (map.to_ascii_lowercase().as_str(), block, id) {
        ("m23", "3", 1) => (332, 218, &[0x0ff; 8]),
        ("m23", "3", 2) => (332, 20, &[0x0ff; 8]),
        ("m23", "3", 3) => (15, 222, &[0x0ff; 8]),
        ("m23", "3", 4) => (15, 15, &[0x0ff; 8]),
        ("m23", "3", 5) => (173, 118, &[0x0ff; 9]),
        ("m11", "1", 3) => (38, 383, &[0x004, 0x007, 0x007, 0x007, 0x007, 0x003]),
        ("m11", "1", 9) => (265, 569, &[0x008, 0x00f, 0x00f, 0x00f, 0x00f, 0x005]),
        ("m11", "1", 15) => (533, 524, &[0x00d, 0x00f, 0x00f, 0x00f, 0x00b]),
        ("m11", "1", 21) => (513, 218, &[0x00b, 0x00f, 0x00f, 0x00f, 0x00d]),
        ("m11", "1", 27) => (445, 33, &[0x00f; 4]),
        ("m11", "1", 33) => (170, 31, &[0x00d, 0x00f, 0x00f, 0x00f, 0x00b]),
        ("m11", "1", 39) => (33, 184, &[0x007; 5]),
        ("m15", "2", 4) => (220, 156, &[0x00f; 13]),
        ("m15", "3", 2) => (4, 156, &[0x01f; 13]),
        ("m01", "1", 10) => (185, 56, &[0xe00, 0xff8, 0x1fff, 0x1fff, 0x1fff, 0x1fff, 0x1ffe, 0x0fe, 0x00e]),
        ("m10", "3", 3) => (203, 63, &[0x07f; 12]),
        ("m10", "3", 5) => (69, 13, &[0xfff; 7]),
        ("m10", "3", 7) => (63, 143, &[0x020, 0x039, 0x07f, 0x07f, 0x0ff, 0x0ff, 0x1fe, 0x7fc, 0x7fc, 0x7fc, 0x7f8, 0x7f8, 0x0f0, 0x030]),
        ("m10", "3", 9) => (130, 241, &[0x07f; 13]),
        ("m24", "2", 10) => (52, 165, &[0xfff; 7]),
        ("m24", "3", 6) => (74, 103, &[0x01c, 0x0fc, 0x0fc, 0x0fc, 0x0fe, 0x0fe, 0x0fe, 0x07e, 0x07f, 0x07f, 0x07f, 0x07f, 0x078]),
        ("m24", "3", 8) => (29, 30, &[0x1fff; 7]),
        ("m24", "3", 9) => (114, 85, &[0x200, 0x380, 0x7c0, 0x1fe0, 0x1ff8, 0x1ffd, 0x1fff, 0x17ff, 0x3ff, 0x0ff, 0x07c, 0x03c, 0x008]),
        ("m15", "c1", 28) => (12, 8, &[0x07f; 4]),
        ("m15", "c1", 29) => (12, 19, &[0x07f; 5]),
        ("m15", "c1", 30) => (42, 110, &[0x07f; 4]),
        ("m15", "d", 14) => (102, 38, &[0x07f; 4]),
        ("m15", "d", 15) => (139, 72, &[0x00f; 7]),
        ("m15", "d1", 22) => (98, 42, &[0x00f; 7]),
        ("m15", "a", 10) => (12, 79, &[0x07f; 4]),
        ("m15", "b", 15) => (42, 8, &[0x07f; 4]),
        ("m15", "c", 27) => (49, 12, &[0x00f; 7]),
        ("m15", "c", 28) => (42, 20, &[0x07f; 4]),
        ("m15", "a1", 16) => (12, 8, &[0x07f; 4]),
        ("m15", "a1", 17) => (8, 42, &[0x00f; 7]),
        ("m15", "b1", 13) => (42, 79, &[0x07f; 4]),
        ("m15", "b1", 16) => (8, 72, &[0x00f; 7]),
        ("m19", "2", 7) => (29, 28, &[0x00f; 4]),
        ("m19", "2", 8) => (10, 204, &[0x00f; 5]),
        ("m19", "2", 9) => (109, 185, &[0x00f; 5]),
        ("m19", "2", 10) => (167, 166, &[0x00f; 5]),
        _ => panic!("missing PC plate {map}/{block} #{id}"),
    };
    let mut cells = std::collections::BTreeSet::new();
    for (z, row) in rows.iter().enumerate() {
        for x in 0..16 {
            if row & (1 << x) != 0 {
                cells.insert((min_x + x, min_z + z as i32));
            }
        }
    }
    cells
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; contact clock and footprint samples"]
fn shipped_weight_plate_approaches_match_pc_updates() {
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(path, None)),
    ));
    // ID, outside the 36-unit radius, footprint, valid central cells,
    // procedure at contact, first sound at 30/60 Hz.
    let cases: &[(&str, &str, &[(u16, i32, i32, usize, usize, u32, [i32; 2])])] = &[
        ("M01", "1", &[(10, 189, 60, 86, 26, 0, [10, 18])]),
        (
            "m10",
            "3",
            &[
                (3, 203, 68, 84, 28, 0, [12, 23]),
                (5, 71, 16, 84, 26, 0, [9, 16]),
                (7, 65, 151, 92, 29, 0, [10, 18]),
                (9, 130, 246, 91, 29, 0, [10, 19]),
            ],
        ),
        ("M24", "2", &[(10, 53, 168, 84, 29, 506, [11, 21])]),
        (
            "M24",
            "3",
            &[
                (6, 75, 108, 80, 27, 505, [9, 17]),
                (8, 31, 33, 91, 26, 0, [10, 18]),
                (9, 118, 91, 92, 28, 0, [10, 18]),
            ],
        ),
    ];
    for &(map, block, plates) in cases {
        for (rate, hz) in [30, 60].into_iter().enumerate() {
            let root = assets.load_scn(map, block);
            let component = root.get_component(IScnSceneComponent::uuid()).unwrap();
            let component = component.query_interface::<IScnSceneComponent>().unwrap();
            let scene = component.inner::<ScnScene>();
            scene.load_objects_for_test();
            let origin = scene.nav_min_coord(0);
            let cell = |x: i32, z: i32| {
                Vec3::new(
                    origin.x + (x as f32 + 0.5) * 12.,
                    0.,
                    origin.z + (z as f32 + 0.5) * 12.,
                )
            };
            let actor = CoreEntity::create("test-player".into(), true);
            scene.set_mechanism_player(Some((actor.clone(), 0)));
            scene.set_mechanism_party_count(4);
            let mut fresh = PersistentState::new("OpenPAL3".into());
            scene.snapshot_mechanisms(&mut fresh);
            for &(id, x, z, footprint, usable, proc_id, sounds) in plates {
                scene.restore_mechanisms(&fresh);
                let plate = scene.get_root_object(id.into()).unwrap();
                let p = plate.transform().borrow().position();
                let mut covered = std::collections::BTreeSet::new();
                let mut central = 0;
                let cx = ((p.x - origin.x) / 12.) as i32;
                let cz = ((p.z - origin.z) / 12.) as i32;
                for u in cx - 12..=cx + 12 {
                    for v in cz - 12..=cz + 12 {
                        let point = cell(u, v);
                        if scene.pressure_plate_at(0, &point) == Some(id) {
                            if rate == 0 && std::env::var_os("PAL3_TRACE_PLATES").is_some() {
                                eprintln!("weight-cell {map} {block} {id} {u} {v}");
                            }
                            covered.insert((u, v));
                            central += usize::from((point.x - p.x).hypot(point.z - p.z) <= 36.);
                        }
                    }
                }
                assert_eq!(covered, native_cells(map, block, id), "{map}/{block} #{id}");
                assert_eq!(
                    (covered.len(), central),
                    (footprint, usable),
                    "{map}/{block} #{id}"
                );
                for (cx, accepted) in [(x, false), (x + 1, true)] {
                    let point = cell(cx, z);
                    actor.transform().borrow_mut().set_position(&point);
                    assert_eq!(
                        scene.enter_pressure_plate(0, &point),
                        accepted,
                        "{map}/{block} #{id}"
                    );
                }
                let expected: Vec<_> = (proc_id != 0).then_some(proc_id).into_iter().collect();
                assert_eq!(scene.take_mechanism_procs(), expected);
                let first = sounds[rate];
                let finish = if map == "M24" { first } else { first + 5 * hz };
                let mut requests = vec![];
                for frame in 1..=finish {
                    assert!(scene.update_mechanisms(1. / hz as f32).is_empty());
                    for sound in scene.take_mechanism_sounds() {
                        requests.push((frame, sound.to_lowercase()));
                    }
                    let pos = actor.transform().borrow().position();
                    let y = plate.transform().borrow().position().y;
                    assert!(
                        (pos.y - y - 25.).abs() < 0.0001,
                        "{map} #{id} {frame} {pos:?} {y}"
                    );
                    if frame == first {
                        assert_eq!((pos.x, pos.z), (p.x, p.z));
                    }
                    assert_eq!(
                        scene.mechanism_input_locked(),
                        frame < finish || map == "M24"
                    );
                }
                let mut expected = vec![(first, "we026".to_owned())];
                if map != "M24" {
                    // The native -1 reset samples 99% of the clip after over.
                    let check = || {
                        let bridge = scene.get_root_object(i32::from(id) + 1).unwrap();
                        for (root, end) in [(&plate, 3.3), (&bridge, 1.65)] {
                            let clock = super::super::cvd_entity::sample_clock(root);
                            assert!(
                                (clock - end).abs() < 0.000001,
                                "{map}/{block} #{id}: {clock} vs {end}"
                            );
                        }
                    };
                    check();
                    let mut saved = PersistentState::new("OpenPAL3".into());
                    scene.snapshot_mechanisms(&mut saved);
                    scene.restore_mechanisms(&saved);
                    check();
                    expected.push((first + 50 * (rate as i32 + 1), "wg005".into()));
                    expected.push((
                        first + 125 * (rate as i32 + 1) + 1,
                        if map == "M01" {
                            "wg007".into()
                        } else {
                            "wg011".into()
                        },
                    ));
                }
                assert_eq!(requests, expected, "{map}/{block} #{id}");
            }
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; PAL3 M23 0x420b40 + 0x42f460"]
fn shipped_m23_plate_frame_order() {
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(path, None)),
    ));
    for (hz, stops, sink) in [
        (30, [14, 14, 12, 11, 15], 61),
        (60, [27, 27, 23, 21, 29], 121),
    ] {
        let root = assets.load_scn("M23", "3");
        let component = root.get_component(IScnSceneComponent::uuid()).unwrap();
        component.on_loading();
        let component = component.query_interface::<IScnSceneComponent>().unwrap();
        let scene = component.inner::<ScnScene>();
        let player = scene.get_role_entity(0).unwrap();
        let origin = scene.nav_min_coord(0);
        let dt = 1. / hz as f32;
        for (index, (x, z, dir)) in [
            (331, 222, 1),
            (331, 24, 1),
            (23, 226, -1),
            (23, 19, -1),
            (172, 123, 1),
        ]
        .into_iter()
        .enumerate()
        {
            let id = index as u16 + 1;
            if id == 5 {
                scene.set_mechanism_active(5, true);
            }
            let entity = scene.get_root_object(id.into()).unwrap();
            let start = entity.transform().borrow().position();
            let outside = Vec3::new(
                origin.x + (x as f32 + 0.5) * 12.,
                0.,
                origin.z + (z as f32 + 0.5) * 12.,
            );
            let entry = Vec3::new(outside.x + 12. * dir as f32, 0., outside.z);
            cache_player(scene, outside);
            assert!(!scene.enter_pressure_plate(0, &outside));
            cache_player(scene, entry);
            assert!(scene.enter_pressure_plate(0, &entry));
            assert!(scene.mechanism_input_locked());
            assert_eq!(entity.transform().borrow().position().y, start.y);
            let mut saved = PersistentState::new("OpenPAL3".into());
            scene.snapshot_mechanisms(&mut saved);
            let remaining = if id == 5 { 255 } else { 0 };
            assert_eq!(
                saved.mechanism_states("M23", "3").unwrap()[&id].remaining,
                remaining
            );
            let stop = stops[index];
            let trace = std::env::var_os("PAL3_TRACE_PLATES").is_some();
            for frame in 1..=stop + sink {
                let procs = scene.update_mechanisms(dt);
                let pos = player.transform().borrow().position();
                let height = entity.transform().borrow().position().y;
                if trace {
                    eprintln!(
                        "plate-frame {hz} {id} {frame} {} {} {} {height}",
                        pos.x, pos.y, pos.z
                    );
                }
                assert_eq!(scene.mechanism_input_locked(), frame < stop + sink);
                assert!(scene.take_mechanism_sounds().is_empty());
                assert!((pos.y - height - 1.).abs() < 0.00002);
                if frame <= stop {
                    assert_eq!(height, start.y);
                }
                if frame >= stop {
                    assert_eq!((pos.x, pos.z), (start.x, start.z));
                }
                if frame == stop + 1 {
                    assert!(height < start.y);
                }
                if frame == stop + hz {
                    assert!((height - start.y + 2.5).abs() < 0.00002);
                }
                if frame == stop + sink {
                    assert_eq!(height, start.y - 5.);
                    assert_eq!(procs, [if id == 5 { 105 } else { 500 }]);
                } else {
                    assert!(procs.is_empty());
                }
            }
            assert!(scene.update_mechanisms(dt).is_empty());
            assert!(!scene.enter_pressure_plate(0, &start));
            assert!(!scene.mechanism_input_locked());
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; M24/3 420150, 41c1b0, 41c170"]
fn shipped_m24_contact_chains_keep_distinct_camera_and_input_clocks() {
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(path, None)),
    ));
    let root = assets.load_scn("M24", "3");
    let component = root.get_component(IScnSceneComponent::uuid()).unwrap();
    let component = component.query_interface::<IScnSceneComponent>().unwrap();
    let scene = component.inner::<ScnScene>();
    scene.load_objects_for_test();
    let actor = CoreEntity::create("test-player".into(), true);
    scene.set_mechanism_player(Some((actor.clone(), 0)));
    scene.set_mechanism_party_count(4);
    let mut fresh = PersistentState::new("OpenPAL3".into());
    scene.snapshot_mechanisms(&mut fresh);
    let position = |id| {
        scene
            .get_root_object(id)
            .unwrap()
            .transform()
            .borrow()
            .position()
    };
    // PC contact from the center. The walk samples below add 9 or 17 ticks.
    for (
        hz,
        [
            second,
            lower,
            mover_a,
            mover_b,
            rise_a,
            rise_b,
            follow,
            release,
        ],
    ) in [
        (24, [41, 102, 197, 293, 149, 193, 198, 242]),
        (30, [51, 127, 247, 368, 186, 242, 247, 303]),
        (60, [101, 252, 492, 733, 370, 482, 491, 603]),
        (120, [201, 501, 980, 1460, 736, 960, 977, 1201]),
    ] {
        for (id, x, z) in [(8, 32, 33), (9, 119, 91)] {
            for walk in [false, true] {
                if walk && !matches!(hz, 30 | 60) {
                    continue;
                }
                scene.restore_mechanisms(&fresh);
                let center = position(id);
                let mut start = center;
                let delay = if walk {
                    let origin = scene.nav_min_coord(0);
                    start.x = origin.x + (x as f32 + 0.5) * 12.;
                    start.z = origin.z + (z as f32 + 0.5) * 12.;
                    if hz == 30 { 9 } else { 17 }
                } else {
                    0
                };
                actor.transform().borrow_mut().set_position(&start);
                assert!(
                    scene.enter_pressure_plate(0, &start),
                    "plate {id} {hz} walk {walk}"
                );
                let mut sounds = vec![];
                let a = position(17);
                let b = position(10);
                let last = if id == 8 { mover_b } else { release };
                let unlocked = if id == 8 { lower } else { release };
                for tick in 1 - delay..=last + 1 {
                    assert_eq!(
                        scene.mechanism_input_locked(),
                        tick <= unlocked,
                        "input #{id} {hz} {tick}"
                    );
                    assert!(scene.update_mechanisms(1. / hz as f32).is_empty());
                    for sound in scene.take_mechanism_sounds() {
                        sounds.push((tick, sound.to_lowercase()));
                    }
                    let camera = scene.platform_camera_target();
                    if id == 8 {
                        assert!(camera.is_none());
                        for (object, origin, begin, end, angle) in [
                            (17, a, lower, mover_a, 82_f64),
                            (10, b, mover_a + 1, mover_b, -67_f64),
                        ] {
                            let pos = position(object);
                            if tick < begin {
                                assert_eq!((pos.x, pos.z), (origin.x, origin.z));
                            }
                            if tick == begin {
                                assert_ne!((pos.x, pos.z), (origin.x, origin.z));
                            }
                            if tick >= end {
                                assert!(
                                    (pos.x - origin.x - 120. * angle.cos() as f32).abs() < 0.001
                                );
                                assert!(
                                    (pos.z - origin.z - 120. * angle.sin() as f32).abs() < 0.001
                                );
                            }
                        }
                    } else {
                        assert_eq!(
                            position(3).y == 118.,
                            tick >= rise_a,
                            "platform 3 {hz} {tick}"
                        );
                        assert_eq!(
                            position(4).y == 118.,
                            tick >= rise_b,
                            "platform 4 {hz} {tick}"
                        );
                        if (lower..follow).contains(&tick) {
                            let focus = position(if tick < rise_a { 3 } else { 4 });
                            let target = camera.unwrap();
                            assert_eq!((target.x, target.y, target.z), (focus.x, 118., focus.z));
                        } else {
                            assert!(camera.is_none(), "follow {hz} {tick}");
                        }
                    }
                }
                let next = if id == 8 { mover_a } else { rise_a };
                assert_eq!(
                    sounds,
                    [
                        (1, "we026".into()),
                        (second, "wg005".into()),
                        (lower, "wg005".into()),
                        (next, "wg005".into())
                    ]
                );
                assert_eq!(position(id).y, center.y - 7.);
                assert!(!scene.enter_pressure_plate(0, &center));
                let mut completed = PersistentState::new("OpenPAL3".into());
                scene.snapshot_mechanisms(&mut completed);
                let states = completed.mechanism_states("M24", "3").unwrap();
                assert_eq!(
                    states[&(id as u16)].remaining,
                    if id == 8 { 255 } else { 1 }
                );
                if id == 9 {
                    for object in [3, 4] {
                        assert_eq!(states[&object].remaining, 0);
                        assert!(
                            states[&object]
                                .platform
                                .as_ref()
                                .unwrap()
                                .follow_wait
                                .is_none()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn platform_arrivals_queue_separate_waits_and_repeated_script_triggers() {
    for hz in [24, 30, 60, 120] {
        for repeat in [false, true] {
            let mut platform = node(3, 22, u16::MAX);
            platform.sce_proc_id = 507;
            let scene = scene(vec![platform]);
            let dt = 1. / hz as f32;
            let done = if repeat { 5 * hz + 2 } else { 3 * hz + 1 };
            scene.trigger_mechanism(3);
            for frame in 1..=done + 1 {
                let procs = scene.update_mechanisms(dt);
                let arrival = frame == hz || (repeat && frame == 2 * hz);
                assert_eq!(
                    procs,
                    if arrival { vec![507] } else { vec![] },
                    "{hz} frame {frame}"
                );
                if frame == hz && repeat {
                    scene.trigger_mechanism(3);
                }
                assert_eq!(
                    scene.mechanism_input_locked(),
                    frame < done,
                    "{hz} frame {frame}"
                );
                assert_eq!(
                    scene.platform_camera_target().map(|v| v.y),
                    (frame < 3 * hz + 1).then_some(40.)
                );
            }
            assert_eq!(
                scene
                    .get_root_object(3)
                    .unwrap()
                    .transform()
                    .borrow()
                    .position()
                    .y,
                if repeat { 10. } else { 40. }
            );
        }
    }
}

#[test]
fn type_33_waits_for_the_clock_and_saves_only_a_spent_plate_lowered() {
    // M23 corners and M19 are finite. The M23 center and M15 links
    // reset their saved height even when the on-screen plate stays down.
    for hz in [30, 60] {
        for (uses, pid, link) in [
            (1, 500, u16::MAX),
            (255, 105, u16::MAX),
            (255, 0, 10),
            (1, 0, 3),
        ] {
            let mut source = node(2, 33, link);
            source.sce_proc_id = pid;
            source.remaining_triggers = uses;
            let mut plate = Mechanism::from_node(&source).unwrap();
            plate.begin_contact_plate("ROLE_0".into(), source.position);
            assert!(plate.action_locked());
            assert_eq!(plate.state.remaining, if uses == 1 { 0 } else { 255 });
            plate.finish_plate_approach();
            let dt = 1. / hz as f32;
            for _ in 0..2 * hz {
                assert!(!plate.update(dt, 0.));
            }
            assert!(plate.action_locked());
            assert!((plate.state.height - 5.).abs() < 0.00001);
            assert!(plate.update(dt, 0.));
            assert!(!plate.action_locked());
            assert_eq!(plate.state.height, 5.);
            assert_eq!(plate.completion_proc(), (pid != 0).then_some(pid));
            assert_eq!(plate.target, link);
            assert!(!plate.update(dt, 0.));
            let stored = plate.saved_state();
            let expected = if uses == 1 { 5. } else { 10. };
            assert_eq!(stored.height, expected);
            assert_eq!(stored.action.as_ref().unwrap().position.y, expected);
        }
    }
}

#[test]
fn plate_saves_handle_old_spent_height_and_an_inactive_mid_descent() {
    use crate::openpal3::scene::mechanism::ActionPhase;
    let mut scripted = node(3, 33, u16::MAX);
    scripted.sce_proc_id = 500;
    let plate = || Mechanism::from_node(&scripted).unwrap();
    let mut old = serde_json::to_value(plate().saved_state()).unwrap();
    old.as_object_mut().unwrap().remove("action");
    old["remaining"] = 0.into();
    old["height"] = 5.into();
    let mut restored = plate();
    restored.restore(&serde_json::from_value(old).unwrap());
    let action = restored.state.action.as_ref().unwrap();
    assert_eq!(action.position.y, 5.);
    assert_eq!(action.phase, ActionPhase::Complete);
    assert!(!restored.action_locked());
    assert!(!restored.update(3., 0.));
    assert_eq!(restored.saved_state().height, 5.);

    let mut reusable = plate();
    reusable.begin_contact_plate("ROLE_0".into(), reusable.position);
    reusable.finish_plate_approach();
    assert!(!reusable.update(1., 0.));
    reusable.set_active(false);
    assert!(!reusable.action_locked());
    let mut resumed = plate();
    resumed.restore(
        &serde_json::from_str(&serde_json::to_string(&reusable.saved_state()).unwrap()).unwrap(),
    );
    let action = resumed.state.action.as_ref().unwrap();
    assert_eq!(action.phase, ActionPhase::Moving);
    assert!((action.position.y - 7.5).abs() < 0.0001);
    resumed.set_active(true);
    assert!(resumed.update(1., 0.));
    assert_eq!(resumed.state.height, 5.);
    assert_eq!(resumed.saved_state().height, 10.);
}

#[test]
fn platform_restore_keeps_only_pending_waits_and_drops_hidden_focus() {
    let new_platform = || Mechanism::from_node(&node(3, 22, u16::MAX)).unwrap();
    let mut platform = new_platform();
    platform.activate(true);
    assert!(platform.update(1., 0.));
    assert!(!platform.finish_platform_wait(0.75));
    let mut snapshot = serde_json::to_value(platform.saved_state()).unwrap();
    let mut resumed = new_platform();
    resumed.restore(&serde_json::from_value(snapshot.clone()).unwrap());
    assert!(resumed.action_locked());
    assert!(!resumed.finish_platform_wait(1.));
    assert!(resumed.finish_platform_wait(0.25));
    assert!(!resumed.action_locked());
    snapshot["platform"]
        .as_object_mut()
        .unwrap()
        .remove("follow_wait")
        .unwrap();
    resumed.restore(&serde_json::from_value(snapshot).unwrap());
    assert!(!resumed.action_locked());
    assert!(!resumed.finish_platform_wait(3.));

    let scene = scene(vec![node(3, 22, u16::MAX), node(4, 22, u16::MAX)]);
    scene.trigger_mechanism(3);
    scene.set_mechanism_active(4, false);
    assert!(scene.platform_camera_target().is_some());
    scene.set_mechanism_active(3, false);
    assert!(scene.platform_camera_target().is_none());
    assert!(!scene.mechanism_input_locked());
    scene.set_mechanism_active(3, true);
    assert!(scene.mechanism_input_locked());
}

#[test]
fn stone_snapshots_restore_the_current_height_without_restarting_motion() {
    let setup = || {
        let mut stone = node(4, 17, u16::MAX);
        stone.ladder_nav_coord2.0 = 2;
        let mut floating = node(5, 17, u16::MAX);
        floating.ladder_nav_coord2.0 = 1;
        scene(vec![stone, floating, node(6, 17, u16::MAX)])
    };
    let height = |s: &ScnScene| {
        s.get_root_object(4)
            .unwrap()
            .transform()
            .borrow()
            .position()
            .y
    };
    let moving = setup();
    moving.move_object(4, Vec3::new(0., 18., 0.), 1.);
    moving.advance_object_motion(0.5, false);
    assert_eq!(height(&moving), 19.);
    let mut state = PersistentState::new("OpenPAL3".into());
    moving.snapshot_mechanisms(&mut state);
    let states = state
        .mechanism_states(moving.name(), moving.sub_name())
        .unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[&4].height, 19.);
    let state = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
    let fresh = setup();
    for s in [&moving, &fresh] {
        s.restore_mechanisms(&state);
        s.advance_object_motion(2., false);
        assert_eq!(height(s), 19.);
        assert!(!s.mechanism_input_locked());
        assert!(s.update_mechanisms(1.).is_empty());
        s.restore_mechanisms_except(&state, &[4]);
        assert_eq!(height(s), 10.);
        s.restore_mechanisms(&state);
        assert_eq!(height(s), 19.);
        s.restore_mechanisms(&PersistentState::new("OpenPAL3".into()));
        assert_eq!(height(s), 10.);
    }
}
