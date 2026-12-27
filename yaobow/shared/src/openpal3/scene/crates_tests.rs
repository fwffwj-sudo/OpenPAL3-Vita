use super::*;
use crate::openpal3::comdef::IScnSceneComponent;
use radiance::scene::CoreEntity;

fn with_room(
    assets: &Rc<AssetManager>,
    map: &str,
    block: &str,
    run: impl FnOnce(&ScnScene, &ComRc<IEntity>),
) {
    let root = assets.load_scn_deferred(map, block);
    let comp = root
        .get_component(IScnSceneComponent::uuid())
        .unwrap()
        .query_interface::<IScnSceneComponent>()
        .unwrap();
    let scene = comp.inner::<ScnScene>();
    scene.load_objects_for_test();
    let actor = CoreEntity::create("ROLE_0".into(), true);
    root.add_entity(actor.clone());
    scene.set_mechanism_player(Some((actor.clone(), 0)));
    run(scene, &actor);
    root.unload();
}

fn position(scene: &ScnScene, id: u16) -> Vec3 {
    scene
        .get_root_object(id.into())
        .unwrap()
        .transform()
        .borrow()
        .position()
}

fn push(scene: &ScnScene, actor: &ComRc<IEntity>, id: u16, cell: (i32, i32), hz: u32) {
    let start = scene
        .walk_cell_center(0, cell)
        .unwrap_or_else(|| panic!("blocked stand {cell:?}"));
    actor.transform().borrow_mut().set_position(&start);
    assert_eq!(scene.pal3_f_target(0, &start), Some(id), "stand {cell:?}");
    if hz == 60 {
        let target = ClickTarget::Object(id);
        let anchor = scene.click_position(0, target).unwrap();
        assert!(scene.click_reachable(0, start, target, anchor));
        scene.activate_click(0, start, target);
    } else {
        assert_eq!(scene.interact_mechanism(0, &start), Some(None));
    }
    assert!(scene.mechanism_input_locked());
    assert!(!scene.allows_saving(0, start));
    let dt = 1. / hz as f32;
    let mut pushed = 0;
    for _ in 0..3 * hz {
        if !scene.mechanism_input_locked() {
            break;
        }
        let moving = scene
            .mechanisms
            .borrow()
            .iter()
            .find(|m| m.id == id)
            .unwrap()
            .state
            .action
            .as_ref()
            .unwrap()
            .phase
            == ActionPhase::Moving;
        pushed += u32::from(moving);
        assert!(scene.update_mechanisms(dt).is_empty());
    }
    assert_eq!(
        pushed,
        if hz == 30 { 19 } else { 38 },
        "push {id} at {cell:?}"
    );
    assert!(!scene.mechanism_input_locked());
    let end = actor.transform().borrow().position();
    assert!(
        scene.get_distance_to_border_by_scene_coord(0, &end) > 0.,
        "stuck after {cell:?}"
    );
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_penglai_censer_repairs_legacy_pose_and_footprint() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    with_room(&assets, "M06", "2", |scene, actor| {
        let home = position(scene, 9);
        let footprint = || {
            scene
                .nav
                .box_cells
                .borrow()
                .iter()
                .filter_map(|(&cell, ids)| ids.contains(&9).then_some(cell))
                .collect::<std::collections::BTreeSet<_>>()
        };
        let cells = footprint();
        assert!(cells.contains(&(0, 184, 170)));
        let mut saved = PersistentState::new("censer".into());
        let start = scene.walk_cell_center(0, (179, 171)).unwrap();
        actor.transform().borrow_mut().set_position(&start);
        assert_eq!(scene.interact_mechanism(0, &start), Some(None));
        let mut moved = false;
        let mut calls = Vec::new();
        for _ in 0..120 {
            calls.extend(scene.update_mechanisms(1. / 30.));
            if !scene.mechanism_input_locked() {
                break;
            }
            let at = position(scene, 9);
            if !moved && Vec3::sub(&at, &home).norm() > 1. {
                scene.snapshot_mechanisms(&mut saved);
                let a = saved.mechanism_states("M06", "2").unwrap()[&9]
                    .action
                    .as_ref()
                    .unwrap();
                assert_eq!(a.phase, ActionPhase::Moving);
                assert!(Vec3::sub(&a.position, &at).norm() < 0.01);
                moved = true;
            }
        }
        assert!(moved);
        assert_eq!(calls, [500]);
        scene.snapshot_mechanisms(&mut saved);
        let pushed = position(scene, 9);
        assert!((pushed.x - home.x - PUSH).abs() < 0.01);
        assert_ne!(footprint(), cells);
        let mut legacy = saved.mechanism_states("M06", "2").unwrap().clone();
        let a = legacy.get_mut(&9).unwrap().action.as_mut().unwrap();
        assert!(Vec3::sub(&a.position, &home).norm() < 0.01);
        // Beta 75 stored the completed push as the next visit's starting pose.
        a.position = pushed;
        a.target = pushed;
        a.elapsed = PUSH / SPEED;
        saved.set_mechanism_states("M06", "2", legacy);
        scene.restore_mechanisms(&saved);
        assert!(Vec3::sub(&position(scene, 9), &home).norm() < 0.01);
        assert_eq!(footprint(), cells);
        assert_eq!(scene.pal3_f_target(0, &start), Some(9));
        assert!(!scene.mechanism_input_locked());
        assert!(scene.update_mechanisms(1. / 30.).is_empty());
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the five underworld lock rooms"]
fn shipped_underworld_pushes_release_only_one_exit_and_survive_reload() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    for (room, id, doors, x, near, far) in [
        ("1", 5, [3, 4], 185, 67, 73),
        ("2", 4, [5, 6], 184, 72, 78),
        ("3", 4, [5, 6], 194, 80, 85),
        ("4", 5, [6, 7], 188, 70, 76),
        ("6", 4, [5, 6], 179, 73, 79),
    ] {
        with_room(&assets, "M21", room, |scene, actor| {
            let before = position(scene, id);
            let mut initial = PersistentState::new("unmoved".into());
            scene.snapshot_mechanisms(&mut initial);
            let check = |open: u8| {
                assert_eq!(scene.switch_state(id), open);
                for (i, gate) in doors.into_iter().enumerate() {
                    let free = open == i as u8 + 1;
                    assert_eq!(scene.switch_state(gate) != 0, free);
                    let mut count = 0;
                    for (&(l, x, z), ids) in scene.nav.box_cells.borrow().iter() {
                        if ids.contains(&gate) {
                            assert_eq!(scene.nav.box_at(l, x, z), !free);
                            count += 1;
                        }
                    }
                    assert!(count > 0);
                }
            };
            for (stand, dir, state) in [(near, 1., 2), (far, -1., 1)] {
                for hz in [30, 60] {
                    scene.restore_mechanisms(&initial);
                    check(0);
                    push(scene, actor, id, (x, stand), hz);
                    check(state);
                    let after = position(scene, id);
                    assert!((after.z - before.z - dir * PUSH).abs() < 0.01);
                    assert_eq!(scene.take_mechanism_sounds(), ["we025", "wg005"]);
                    let mut moving = PersistentState::new("sinking".into());
                    scene.snapshot_mechanisms(&mut moving);
                    scene.restore_mechanisms(&initial);
                    check(0);
                    scene.restore_mechanisms(&moving);
                    assert_eq!(position(scene, id).z, after.z);
                    check(state);
                    let gate = doors[state as usize - 1];
                    let top = position(scene, gate).y;
                    scene.update_mechanisms(2.);
                    assert!(position(scene, gate).y < top - 1.);
                    check(state);
                    let (bx, bz) = scene.nav.cell_at(0, &after).unwrap();
                    let reverse = (1..=6)
                        .map(|d| (bx, bz + d * dir as i32))
                        .find(|&p| scene.walk_cell_center(0, p).is_some())
                        .unwrap();
                    push(scene, actor, id, reverse, hz);
                    check(0);
                    assert!((position(scene, id).z - before.z).abs() < 0.01);
                    scene.update_mechanisms(2.);
                    scene.take_mechanism_sounds();
                }
            }
        });
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the first underworld lock"]
fn shipped_side_push_does_not_unlock_a_gate_or_strand_the_player() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    with_room(&assets, "M21", "1", |scene, actor| {
        let before = position(scene, 5);
        let start = scene.walk_cell_center(0, (182, 70)).unwrap();
        actor.transform().borrow_mut().set_position(&start);
        assert_eq!(scene.pal3_f_target(0, &start), Some(5));
        assert_eq!(scene.interact_mechanism(0, &start), Some(None));
        assert!(scene.mechanism_input_locked());
        for _ in 0..90 {
            assert!(scene.update_mechanisms(1. / 30.).is_empty());
        }
        assert!(!scene.mechanism_input_locked());
        assert!(Vec3::sub(&position(scene, 5), &before).norm() < 0.01);
        for id in [3, 4, 5] {
            assert_eq!(scene.switch_state(id), 0);
        }
        let end = actor.transform().borrow().position();
        assert!(scene.get_distance_to_border_by_scene_coord(0, &end) > 0.);
        push(scene, actor, 5, (185, 67), 30);
        assert_eq!(scene.switch_state(4), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the Sword Grave block models"]
fn shipped_crate_tops_supply_the_six_sword_grave_footprints() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    with_room(&assets, "M24", "3", |scene, _| {
        for (id, x0, z0, x1, z1) in [
            (11, 53, 2, 59, 9),
            (12, 48, 2, 55, 9),
            (13, 139, 155, 146, 162),
            (15, 121, 170, 127, 177),
            (16, 116, 170, 123, 177),
            (29, 116, 166, 123, 172),
        ] {
            let registered = || {
                scene
                    .nav
                    .crate_tops
                    .borrow()
                    .iter()
                    .filter_map(|(&key, tops)| tops.iter().any(|&(i, _)| i == id).then_some(key))
                    .collect::<HashSet<_>>()
            };
            let expected = (x0..=x1)
                .flat_map(|x| (z0..=z1).map(move |z| (0, x, z)))
                .collect();
            assert_eq!(registered(), expected, "block {id}");
            let top = position(scene, id).y + 49.9628;
            let x = (x0 + x1) / 2;
            let z = (z0 + z1) / 2;
            let stand = scene.walk_cell_center(0, (x, z)).unwrap();
            assert!(
                (stand.y - top).abs() < 0.01,
                "block {id} {stand:?} != {top}"
            );
            scene.set_mechanism_active(id, false);
            assert!(registered().is_empty());
            scene.set_mechanism_active(id, true);
            assert_eq!(registered(), expected);
        }
        let mut state = PersistentState::new("surface".into());
        scene.snapshot_mechanisms(&mut state);
        scene.set_mechanism_active(11, false);
        scene.set_mechanism_active(12, false);
        scene.restore_mechanisms(&state);
        // Both of these blocks have zero uses, neither may disappear.
        for (x, z) in [(50, 6), (56, 6)] {
            let top = scene.walk_cell_center(0, (x, z)).unwrap();
            assert!(top.y > 109.);
        }
    })
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the Sword Grave movable crates"]
fn shipped_sword_grave_pushes_leave_the_next_block_reachable() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    for (block, cases) in [
        (
            "5",
            &[
                (17, (15, 258), (-1, 0)),
                (11, (12, 251), (0, -1)),
                (8, (14, 248), (1, 0)),
            ][..],
        ),
        (
            "6",
            &[
                (22, (108, 134), (1, 0)),
                (19, (112, 128), (0, -1)),
                (10, (231, 199), (-1, 0)),
            ],
        ),
    ] {
        with_room(&assets, "M24", block, |scene, actor| {
            let mut original = PersistentState::new("crates".into());
            scene.snapshot_mechanisms(&mut original);
            for hz in [30, 60] {
                scene.restore_mechanisms(&original);
                for &(id, stand, (dx, dz)) in cases {
                    let old = position(scene, id);
                    push(scene, actor, id, stand, hz);
                    let moved = position(scene, id);
                    let delta = Vec3::sub(&moved, &old);
                    assert!(
                        (delta.x - PUSH * dx as f32).abs() < 0.01
                            && (delta.z - PUSH * dz as f32).abs() < 0.01,
                        "{id} {delta:?}"
                    );
                    let mut saved = PersistentState::new("pushed".into());
                    scene.snapshot_mechanisms(&mut saved);
                    scene.restore_mechanisms(&original);
                    scene.restore_mechanisms(&saved);
                    assert!(Vec3::sub(&position(scene, id), &moved).norm() < 0.01);
                    let (x, z) = scene.nav.cell_at(0, &moved).unwrap();
                    assert!(scene.nav.box_at(0, x, z));
                }
            }
        });
    }
}
