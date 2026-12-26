use super::*;
use crate::openpal3::{comdef::IScnSceneComponent, scene::mechanism_tests::UnusedFactory};
use radiance::scene::CoreEntity;

fn visit(sub: i32, test: impl FnOnce(&ScnScene, ComRc<IEntity>)) {
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(path, None)),
    ));
    let root = assets.load_scn("M16", &sub.to_string());
    let component = root.get_component(IScnSceneComponent::uuid()).unwrap();
    let component = component.query_interface::<IScnSceneComponent>().unwrap();
    let scene = component.inner::<ScnScene>();
    scene.load_objects_for_test();
    let player = CoreEntity::create("ROLE_0".into(), true);
    root.add_entity(player.clone());
    scene.set_mechanism_player(Some((player.clone(), 0)));
    test(scene, player);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; 42ad40, 421dd0, 421380"]
fn shipped_m16_flower_circles_and_platform_loot() {
    // SCN id, centers of the two POL variants, clipped cell totals.
    let cases: &[&[(u16, i32, i32, i32, i32, usize, usize)]] = &[
        &[
            (5, 49, 278, 49, 278, 613, 81),
            (7, 169, 170, 169, 170, 613, 81),
            (8, 212, 137, 212, 137, 613, 81),
            (9, 252, 262, 252, 261, 613, 81),
            (10, 123, 85, 123, 85, 613, 81),
            (11, 66, 155, 66, 155, 197, 197),
        ],
        &[
            (3, 206, 245, 206, 245, 613, 81),
            (4, 17, 84, 17, 84, 613, 81),
            (5, 190, 41, 190, 40, 613, 81),
            (15, 223, 143, 223, 143, 197, 197),
            (16, 255, 272, 254, 272, 375, 64),
        ],
        &[
            (3, 191, 175, 191, 175, 613, 81),
            (4, 217, 59, 217, 59, 613, 81),
            (5, 135, 25, 135, 25, 613, 81),
            (6, 63, 106, 63, 106, 197, 197),
        ],
        &[
            (3, 123, 208, 123, 208, 481, 81),
            (4, -4, 171, -4, 171, 211, 8),
            (5, 14, 107, 14, 107, 613, 81),
            (6, 14, 9, 14, 9, 550, 81),
            (7, 153, 9, 153, 9, 550, 81),
            (15, 139, 102, 139, 102, 197, 197),
        ],
        &[
            (4, 93, 134, 93, 134, 613, 81),
            (5, 168, 91, 168, 91, 613, 81),
            (11, 60, 7, 60, 7, 506, 81),
            (13, 41, 92, 41, 92, 197, 197),
        ],
    ];
    for (i, expected) in cases.iter().enumerate() {
        let sub = i as i32 + 1;
        visit(sub, |scene, player| {
            let mut fresh = PersistentState::new("PAL3".into());
            scene.snapshot_mechanisms(&mut fresh);
            for closed in [false, true, false] {
                scene.set_flowers_closed(closed);
                let flowers = scene.nav.flowers.borrow();
                assert_eq!(flowers.len(), expected.len());
                for &(id, x, z, x2, z2, open_count, closed_count) in *expected {
                    let f = &flowers[&id];
                    let (cx, cz) = if closed { (x2, z2) } else { (x, z) };
                    assert_eq!(f.center, (cx, cz), "M16/{sub} #{id} {closed}");
                    assert_eq!(
                        f.radius,
                        if open_count == 197 {
                            8
                        } else if closed {
                            5
                        } else {
                            14
                        }
                    );
                    let mut count = 0;
                    for x in cx - 15..=cx + 15 {
                        for z in cz - 15..=cz + 15 {
                            let Some(point) = scene.nav.get(0, x, z) else {
                                continue;
                            };
                            if !f.contains(0, x, z) {
                                continue;
                            }
                            count += 1;
                            let raw = &scene.nav.nav_file.maps[0].map[z as usize][x as usize];
                            let walkable = raw.distance_to_border as u8 >= 2;
                            let height = if walkable && !f.lift {
                                raw.height.max(f.height)
                            } else {
                                f.height
                            };
                            assert!(
                                (height - point.height).abs() < 0.0001,
                                "height {sub} {id} {x} {z}"
                            );
                            assert_eq!(
                                point.distance_to_border > 0,
                                !closed || f.lift || walkable,
                                "passage {sub} {id} {x} {z}"
                            );
                        }
                    }
                    assert_eq!(count, if closed { closed_count } else { open_count });
                }
            }
            for (block, id, x, z, item, frames) in [
                (1, 24, 254, 257, 6207, [19, 37]),
                (1, 29, 119, 83, 6212, [19, 37]),
                (3, 19, 140, 24, 6219, [20, 38]),
                (4, 17, 0, 172, 6209, [6, 12]),
                (4, 18, 118, 206, 6212, [19, 37]),
                (5, 18, 166, 96, 6209, [19, 37]),
            ] {
                if block != sub {
                    continue;
                }
                for (hz, finish) in [30, 60].into_iter().zip(frames) {
                    scene.restore_mechanisms(&fresh);
                    let origin = scene.nav_min_coord(0);
                    let point = scene.nav.get(0, x, z).unwrap();
                    assert!(point.distance_to_border > 0);
                    let from = Vec3::new(
                        origin.x + (x as f32 + 0.5) * 12.,
                        point.height + 1.,
                        origin.z + (z as f32 + 0.5) * 12.,
                    );
                    player.transform().borrow_mut().set_position(&from);
                    assert_eq!(scene.pal3_f_target(0, &from), Some(id), "M16/{block} #{id}");
                    assert_eq!(scene.interact_mechanism(0, &from), Some(None));
                    for tick in 1..=finish + 1 {
                        scene.update_mechanisms(1. / hz as f32);
                        let expected = if tick == finish {
                            vec![(item, 0)]
                        } else {
                            vec![]
                        };
                        assert_eq!(
                            scene.take_pickup_rewards(),
                            expected,
                            "M16/{block} #{id} {hz} Hz {tick}"
                        );
                    }
                }
            }
        });
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; type 38 jump and four-second contact"]
fn shipped_m16_lifts_start_only_after_continuous_contact_or_landing() {
    for (block, id, up, down) in [
        (1, 11, 101, 0),
        (2, 15, 105, 0),
        (3, 6, 107, 102),
        (4, 15, 0, 106),
        (5, 13, 0, 108),
    ] {
        visit(block, |scene, player| {
            let platform = scene.get_root_object(id).unwrap();
            let center = platform.transform().borrow().position();
            let from = Vec3::new(center.x + 20., center.y + 1., center.z);
            for (hz, activation, arrive, finish) in [(30, 121, 7, 98), (60, 241, 13, 194)] {
                let dt = 1. / hz as f32;
                for (landed, pid) in [(false, up), (true, down)] {
                    scene.restore_mechanisms(&PersistentState::new("test".into()));
                    assert_eq!(platform.transform().borrow().position().y, center.y);
                    assert_eq!(scene.nav.flowers.borrow()[&(id as u16)].height, center.y);
                    player.transform().borrow_mut().set_position(&from);
                    if !landed {
                        for _ in 0..3 {
                            assert!(!scene.enter_flower(0, from, 1., false));
                        }
                        assert!(!scene.enter_flower(
                            0,
                            Vec3::new(from.x + 300., center.y, from.z),
                            1.,
                            false
                        ));
                        for tick in 0..activation {
                            assert!(
                                !scene.enter_flower(0, from, dt, false),
                                "early {block} {hz} {tick}"
                            );
                        }
                    }
                    assert_eq!(scene.enter_flower(0, from, dt, landed), pid != 0);
                    assert_eq!(scene.mechanism_input_locked(), pid != 0);
                    if pid == 0 {
                        continue;
                    }
                    for tick in 1..=finish + 1 {
                        let procs = scene.update_mechanisms(dt);
                        assert_eq!(
                            procs,
                            if tick == finish { vec![pid] } else { vec![] },
                            "{block}/{id} {hz} {tick}"
                        );
                        let p = player.transform().borrow().position();
                        let y = platform.transform().borrow().position().y;
                        if tick >= arrive {
                            assert!((p.x - center.x).abs() < 0.001);
                        }
                        if tick <= arrive {
                            assert_eq!(y, center.y);
                        } else {
                            assert_eq!(p.y, y);
                        }
                        if tick >= finish {
                            assert!(
                                (y - center.y - if landed { -200. } else { 200. }).abs() < 0.001
                            );
                        }
                        assert_eq!(scene.mechanism_input_locked(), tick < finish);
                    }
                }
            }
        });
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; M16/4 #22 real switch and scene restoration"]
fn shipped_m16_f_switch_toggles_twice_and_restores_other_floors() {
    let mut saved = PersistentState::new("M16".into());
    visit(4, |scene, player| {
        let mut entity = scene.get_root_object(22).unwrap();
        for closed in [true, false] {
            let mut pos = entity.transform().borrow().position();
            pos.x -= 10.;
            player.transform().borrow_mut().set_position(&pos);
            assert!((ScnScene::interaction_radius(&entity) - 176.29907).abs() < 0.001);
            assert!((cvd_entity::animation_duration(&entity) - 2. / 3.).abs() < 0.0001);
            assert_eq!(scene.pal3_f_target(0, &pos), Some(22));
            assert_eq!(scene.interact_mechanism(0, &pos), Some(None));
            assert_eq!(scene.switch_state(22), u8::from(closed));
            assert_eq!(scene.flowers.closed.get(), closed);
            assert_eq!(
                scene.nav.flowers.borrow()[&3].radius,
                if closed { 5 } else { 14 }
            );
            assert_eq!(scene.nav.flowers.borrow()[&15].radius, 8);
            assert!(scene.mechanism_input_locked());
            for _ in 0..180 {
                assert!(scene.update_mechanisms(1. / 60.).is_empty());
                if !scene.mechanism_input_locked() {
                    break;
                }
            }
            assert!(!scene.mechanism_input_locked());
            assert!(scene.take_mechanism_sounds().is_empty());
            let next = scene.get_root_object(22).unwrap();
            assert!(!std::ptr::eq(&*entity, &*next));
            entity = next;
            if closed {
                scene.snapshot_mechanisms(&mut saved);
                let state = &saved.mechanism_states("M16", "4").unwrap()[&22];
                assert_eq!((state.remaining, state.switched), (255, 1));
            }
        }
    });
    let restored = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    for block in [1, 4] {
        visit(block, |scene, _| {
            let old = scene.get_root_object(22);
            scene.restore_mechanisms(&restored);
            assert!(scene.flowers.closed.get());
            assert!(
                scene
                    .nav
                    .flowers
                    .borrow()
                    .values()
                    .all(|f| f.lift || f.radius == 5 && !f.enabled)
            );
            if block == 4 {
                assert_eq!(scene.switch_state(22), 1);
                assert!(!std::ptr::eq(
                    &*old.unwrap(),
                    &*scene.get_root_object(22).unwrap()
                ));
            }
            assert!(!scene.mechanism_input_locked());
            assert!(scene.take_mechanism_sounds().is_empty());
        });
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; 425aa3 and 425dcc with original CVD dimensions"]
fn shipped_m16_flower_switch_distance_boundaries() {
    visit(4, |scene, player| {
        let mut fresh = PersistentState::new("PAL3".into());
        scene.snapshot_mechanisms(&mut fresh);
        for (distance, selected, immediate) in [
            (102.88, true, true),
            (200.289, true, true),
            (200.309, true, false),
            (239.859, true, false),
            (239.879, false, false),
        ] {
            scene.restore_mechanisms(&fresh);
            let center = scene
                .get_root_object(22)
                .unwrap()
                .transform()
                .borrow()
                .position();
            let dir = Vec3::normalized(&Vec3::new(-48., 0., 91.));
            let from = Vec3::add(&center, &Vec3::scalar_mul(distance, &dir));
            player
                .transform()
                .borrow_mut()
                .set_position(&from)
                .look_at(&center);
            assert_eq!(
                scene.pal3_f_target(0, &from),
                selected.then_some(22),
                "{distance}"
            );
            assert_eq!(scene.interact_mechanism(0, &from), selected.then_some(None));
            assert_eq!(scene.switch_state(22), u8::from(immediate));
            assert_eq!(scene.mechanism_input_locked(), selected);
            for _ in 0..120 {
                if !scene.mechanism_input_locked() {
                    break;
                }
                scene.update_mechanisms(1. / 30.);
            }
            assert_eq!(scene.flowers.closed.get(), selected);
            assert!(!scene.mechanism_input_locked());
        }
    });
}
