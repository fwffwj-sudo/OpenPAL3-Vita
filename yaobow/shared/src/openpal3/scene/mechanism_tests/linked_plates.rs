//! Type 33 plates with no SCE of their own. The target appears earlier in
//! each original SCN and receives its first update on the following tick.
use super::super::cvd_entity::sample_clock;
use super::*;
use crate::openpal3::comdef::IScnSceneComponent;

#[test]
#[ignore = "requires PAL3_ASSET_PATH; PAL3 420b40 -> 42bf90 -> 424c20"]
fn shipped_linked_plates_keep_the_switch_or_platform_wait() {
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    ));
    // Scene, plate, layer, link, target SCE, outside/inside cells, then the
    // stop, target arrival and final wait ticks at 30 and 60 Hz.
    #[rustfmt::skip]
    let cases = [
        ("M15", "c1", 28, 1, 10, 108, (17, 12, 17, 11), [(8, 159, 159), (15, 316, 316)]),
        ("M15", "c1", 29, 1, 4, 116, (15, 18, 15, 19), [(11, 162, 162), (20, 321, 321)]),
        ("M15", "c1", 30, 1, 6, 120, (44, 114, 44, 113), [(9, 160, 160), (16, 317, 317)]),
        ("M15", "d", 14, 0, 3, 112, (104, 42, 104, 41), [(9, 160, 160), (16, 317, 317)]),
        ("M15", "d", 15, 0, 4, 113, (143, 74, 142, 74), [(7, 158, 158), (13, 314, 314)]),
        ("M15", "d1", 22, 0, 2, 118, (102, 47, 101, 47), [(8, 159, 159), (15, 316, 316)]),
        ("M15", "a", 10, 0, 3, 107, (17, 83, 17, 82), [(8, 159, 159), (15, 316, 316)]),
        ("M15", "b", 15, 0, 3, 109, (47, 12, 47, 11), [(8, 159, 159), (15, 316, 316)]),
        ("M15", "c", 27, 0, 7, 111, (48, 15, 49, 15), [(10, 161, 161), (19, 320, 320)]),
        ("M15", "c", 28, 1, 4, 110, (44, 19, 44, 20), [(10, 161, 161), (18, 319, 319)]),
        ("M15", "a1", 16, 0, 3, 115, (14, 12, 14, 11), [(8, 159, 159), (15, 316, 316)]),
        ("M15", "a1", 17, 0, 4, 117, (12, 47, 11, 47), [(8, 159, 159), (15, 316, 316)]),
        ("M15", "b1", 13, 0, 4, 119, (47, 83, 47, 82), [(8, 159, 159), (14, 315, 315)]),
        ("M15", "b1", 16, 0, 5, 114, (12, 77, 11, 77), [(9, 160, 160), (16, 317, 317)]),
        ("M19", "2", 7, 0, 3, 0, (32, 32, 32, 31), [(9, 195, 256), (16, 386, 507)]),
        ("M19", "2", 8, 0, 4, 0, (9, 205, 10, 205), [(9, 189, 250), (16, 374, 495)]),
        ("M19", "2", 9, 0, 5, 0, (113, 186, 112, 186), [(9, 193, 254), (16, 383, 504)]),
        ("M19", "2", 10, 0, 6, 0, (166, 167, 167, 167), [(9, 196, 257), (16, 388, 509)]),
    ];
    let trace = std::env::var_os("PAL3_TRACE_LINKED").is_some();
    for (map, block, id, layer, target, pid, (x0, z0, x1, z1), timings) in cases {
        let root = assets.load_scn(map, block);
        let component = root
            .get_component(IScnSceneComponent::uuid())
            .unwrap()
            .query_interface::<IScnSceneComponent>()
            .unwrap();
        let scene = component.inner::<ScnScene>();
        scene.load_objects_for_test();
        let origin = scene.nav_min_coord(layer);
        let point = |x: i32, z: i32| {
            Vec3::new(
                origin.x + (x as f32 + 0.5) * 12.,
                0.,
                origin.z + (z as f32 + 0.5) * 12.,
            )
        };
        let pos = |v: u16| {
            scene
                .get_root_object(v.into())
                .unwrap()
                .transform()
                .borrow()
                .position()
        };
        let plate = pos(id);
        let goal = pos(target);
        let (cx, cz) = (
            ((plate.x - origin.x) / 12.) as i32,
            ((plate.z - origin.z) / 12.) as i32,
        );
        let mut cells = std::collections::BTreeSet::new();
        for x in cx - 10..=cx + 10 {
            for z in cz - 10..=cz + 10 {
                if scene.pressure_plate_at(layer, &point(x, z)) == Some(id) {
                    cells.insert((x, z));
                    if trace {
                        eprintln!("linked-cell {map} {block} {id} {x} {z}");
                    }
                }
            }
        }
        assert_eq!(
            cells,
            plates::native_cells(map, block, id),
            "{map}/{block} #{id}"
        );
        let mut fresh = PersistentState::new("OpenPAL3".into());
        scene.snapshot_mechanisms(&mut fresh);
        let outside = point(x0, z0);
        let inside = point(x1, z1);
        let actor = CoreEntity::create("ROLE_0".into(), true);
        scene.set_mechanism_player(Some((actor.clone(), layer)));
        for (hz, (stop, arrive, release)) in [30, 60].into_iter().zip(timings) {
            let contact = stop + 2 * hz + 1;
            let dt = 1. / hz as f32;
            let key = format!("{map}/{block} #{id} -> {target}, {hz}Hz");
            scene.restore_mechanisms(&fresh);
            actor.transform().borrow_mut().set_position(&outside);
            assert!(!scene.enter_pressure_plate(layer, &outside), "{key}");
            actor.transform().borrow_mut().set_position(&inside);
            assert!(scene.enter_pressure_plate(layer, &inside), "{key}");
            assert!(scene.take_mechanism_procs().is_empty());
            assert!(scene.take_mechanism_sounds().is_empty());
            for tick in 1..=release + 1 {
                let procs = scene.update_mechanisms(dt);
                let expected = if pid != 0 && tick == arrive {
                    vec![pid]
                } else {
                    vec![]
                };
                assert_eq!(procs, expected, "{key}, scripts on {tick}");
                let sounds = scene.take_mechanism_sounds();
                if tick == contact {
                    assert_eq!(sounds.len(), 1, "{key}");
                    assert!(
                        sounds[0].eq_ignore_ascii_case(if pid == 0 { "wg005" } else { "wg004" }),
                        "{key}: {sounds:?}"
                    );
                } else {
                    assert!(sounds.is_empty(), "{key}, sound at {tick}");
                }
                assert_eq!(
                    scene.mechanism_input_locked(),
                    tick < release,
                    "{key}, lock on {tick}"
                );
                let role = actor.transform().borrow().position();
                if tick == stop {
                    assert!((role.x - plate.x).hypot(role.z - plate.z) < 0.002, "{key}");
                    assert_eq!(pos(id).y, plate.y);
                }
                if tick >= contact {
                    assert_eq!(pos(id).y, plate.y - 5., "{key}");
                    assert_eq!(role.y, pos(id).y + 1., "{key}");
                }
                if pid == 0 {
                    let height = pos(target).y;
                    if tick <= contact {
                        assert_eq!(height, goal.y, "{key}");
                    } else if tick < arrive {
                        assert!(height > goal.y && height < -22., "{key} at {tick}");
                    } else {
                        assert_eq!(height, -22., "{key}");
                    }
                    assert_eq!(
                        scene.platform_camera_target().map(|v| v.y),
                        (tick >= contact && tick < release).then_some(-22.),
                        "{key} at {tick}"
                    );
                }
                if tick >= contact && tick <= release {
                    let sample = if pid == 0 {
                        pos(target).y
                    } else {
                        let clock = sample_clock(&scene.get_root_object(target.into()).unwrap());
                        let expected = if tick == release {
                            5.94
                        } else {
                            (f64::from(dt) * 2. * f64::from(tick - contact)) as f32
                        };
                        assert!(
                            (clock - expected).abs() < 0.000001,
                            "{key} {tick} {clock} vs {expected}"
                        );
                        clock
                    };
                    if trace {
                        eprintln!("linked-target {map} {block} {id} {hz} {tick} {sample}");
                    }
                }
                if trace && tick <= contact {
                    eprintln!(
                        "linked-frame {map} {block} {id} {hz} {tick} {} {} {} {}",
                        role.x,
                        role.y,
                        role.z,
                        pos(id).y
                    );
                }
            }
            let last = actor.transform().borrow().position();
            assert!(!scene.enter_pressure_plate(layer, &last));
            let mut used = PersistentState::new("OpenPAL3".into());
            scene.snapshot_mechanisms(&mut used);
            let states = used.mechanism_states(map, block).unwrap();
            assert_eq!(states[&id].remaining, if pid == 0 { 0 } else { 255 });
            assert_eq!(
                states[&id].height,
                if pid == 0 { plate.y - 5. } else { plate.y }
            );
            scene.restore_mechanisms(&used);
            assert_eq!(pos(id).y, states[&id].height);
            assert!(scene.update_mechanisms(dt).is_empty());
            assert!(scene.take_mechanism_sounds().is_empty());
            assert!(!scene.mechanism_input_locked());
            actor.transform().borrow_mut().set_position(&outside);
            assert!(!scene.enter_pressure_plate(layer, &outside));
            actor.transform().borrow_mut().set_position(&inside);
            assert_eq!(
                scene.enter_pressure_plate(layer, &inside),
                pid != 0,
                "{key}, replay"
            );
        }
    }
}
