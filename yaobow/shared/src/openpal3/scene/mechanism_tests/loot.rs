use super::*;
use crate::openpal3::comdef::IScnSceneComponent;

fn assets() -> Rc<AssetManager> {
    let path = std::env::var("PAL3_ASSET_PATH").expect("PAL3_ASSET_PATH");
    Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(std::path::Path::new(&path), None)),
    ))
}

fn with_scene(assets: &Rc<AssetManager>, map: &str, block: &str, test: impl FnOnce(&ScnScene)) {
    let root = assets.load_scn(map, block);
    let component = root.get_component(IScnSceneComponent::uuid()).unwrap();
    component.on_loading();
    let component = component.query_interface::<IScnSceneComponent>().unwrap();
    test(component.inner::<ScnScene>());
}

fn face_x(scene: &ScnScene, start: Vec3) {
    cache_player(scene, start);
    scene
        .get_role_entity(0)
        .unwrap()
        .transform()
        .borrow_mut()
        .look_at(&Vec3::new(start.x + 10., start.y, start.z));
}

#[test]
fn f_checks_facing_then_nearest_then_radius_in_scn_order() {
    let origin = Vec3::new(0., 10., 0.);
    for (x, expected) in [
        (-95.99, true),
        (-96., false),
        (96., true),
        (99.99, true),
        (100., false),
    ] {
        let mut item = node(1, 24, u16::MAX);
        item.position = Vec3::new(x, 999., 0.);
        let scn = scene(vec![item]);
        face_x(&scn, origin);
        assert_eq!(
            scn.pal3_f_target(0, &origin),
            expected.then_some(1),
            "x={x}"
        );
    }
    for radius in [75., 75.01] {
        let mut near = node(9, 26, u16::MAX);
        near.position.x = 100.;
        let mut far = node(1, 41, u16::MAX);
        far.position.x = 125.;
        let scn = scene(vec![near, far]);
        face_x(&scn, origin);
        attach_bounds(
            &scn.get_root_object(1).unwrap(),
            Vec3::new(-radius, 0., 0.),
            Vec3::new(radius, 1., 0.),
        );
        assert_eq!(scn.pal3_f_target(0, &origin), None);
        scn.set_mechanism_active(9, false);
        assert_eq!(scn.pal3_f_target(0, &origin), (radius > 75.).then_some(1));
    }
    let mut disabled = node(2, 24, u16::MAX);
    disabled.w24 = 1;
    let mut first = node(9, 26, u16::MAX);
    first.position.x = 50.;
    let mut second = node(3, 24, u16::MAX);
    second.position.x = -50.;
    let scn = scene(vec![disabled, first.clone(), second]);
    face_x(&scn, origin);
    restore_chest_phase(&scn, &first, 0, ChestPhase::Opened);
    assert_eq!(scn.pal3_f_target(0, &origin), Some(9));
    assert_eq!(scn.interact_mechanism(0, &origin), None);
    assert!(!scn.mechanism_input_locked());
    scn.set_mechanism_active(9, false);
    assert_eq!(scn.pal3_f_target(0, &origin), Some(3));
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; PC 0x420cd0, 0x42f156, 0x42ad40"]
fn shipped_container_contact_sound_reward_and_footprint() {
    let assets = assets();
    for (map, sub, id, dx, dz, left, top, item, script, rates) in [
        (
            "M01",
            "1",
            83,
            0.,
            -40.,
            200,
            91,
            8101,
            None,
            [(30, 4, 14), (60, 7, 27)],
        ),
        (
            "M17",
            "3",
            22,
            -60.,
            0.,
            169,
            160,
            6319,
            Some(502),
            [(30, 12, 22), (60, 24, 44)],
        ),
    ] {
        for (hz, sound, finish) in rates {
            with_scene(&assets, map, sub, |scene| {
                let entity = scene.get_root_object(id).unwrap();
                let mut start = entity.transform().borrow().position();
                start.x += dx;
                start.z += dz;
                cache_player(scene, start);
                let check_cells = |active| {
                    for x in left - 1..=left + 4 {
                        for z in top - 1..=top + 4 {
                            let inside =
                                (left..left + 4).contains(&x) && (top..top + 4).contains(&z);
                            assert_eq!(
                                scene.nav().box_at(0, x, z),
                                active && inside,
                                "{map} #{id} ({x},{z})"
                            );
                        }
                    }
                };
                check_cells(true);
                assert_eq!(scene.interact_mechanism(0, &start), Some(script));
                scene.set_mechanism_script_running(script.is_some());
                for step in 1..=finish + 1 {
                    assert!(scene.update_mechanisms(1. / hz as f32).is_empty());
                    let sounds = scene.take_mechanism_sounds();
                    assert_eq!(
                        sounds,
                        if step == sound { vec!["wg011"] } else { vec![] },
                        "{map} {hz} hz step {step}"
                    );
                    let rewards = scene.take_pickup_rewards();
                    assert_eq!(
                        rewards,
                        if step == finish {
                            vec![(item, 0)]
                        } else {
                            vec![]
                        },
                        "{map} {hz} hz step {step}"
                    );
                    assert_eq!(scene.mechanism_input_locked(), step < finish);
                    assert_eq!(entity.visible(), step < finish);
                }
                check_cells(false);
                let mut save = PersistentState::new("OpenPAL3".into());
                scene.snapshot_mechanisms(&mut save);
                scene.restore_mechanisms(&save);
                check_cells(false);
                assert_eq!(scene.interact_mechanism(0, &start), None);
            });
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; PC 0x424261 and 0x42b5b0"]
fn shipped_owned_antique_overrides_stale_visibility_on_load() {
    let assets = assets();
    for (map, block, id, item, antique) in [
        ("Q01", "bn07", 3, 6005, true),
        ("M02", "2", 7, 6002, true),
        ("M01", "1", 16, 6201, false),
    ] {
        with_scene(&assets, map, block, |scene| {
            let entity = scene.get_root_object(id).unwrap();
            let position = entity.transform().borrow().position();
            cache_player(scene, position);
            let mut saved = PersistentState::new("OpenPAL3".into());
            saved.set_object_visibility(map, block, [(id as u16, true)].into());
            scene.restore_mechanisms(&saved);
            assert_eq!(
                scene.pal3_f_target(0, &position),
                Some(id as u16),
                "{map}/{block}"
            );
            assert!(saved.grant_world_item(item, &assets.stats_data()));
            scene.restore_mechanisms(&saved);
            assert_eq!(entity.visible(), !antique);
            assert_eq!(
                scene.pal3_f_target(0, &position) == Some(id as u16),
                !antique
            );
            if antique {
                assert!(
                    scene
                        .treasure_mouse_target()
                        .is_none_or(|(p, _)| Vec3::sub(&p, &position).norm2() > 0.)
                );
            }
            assert_eq!(saved.inventory().quantity(item as u32), 1);
            assert!(scene.take_pickup_rewards().is_empty());
        });
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; all five sailing maps"]
fn shipped_floating_chests_use_model_cells_and_survive_retry() {
    let assets = assets();
    let mut save = PersistentState::new("OpenPAL3".into());
    let mut money = 0;
    let data = assets.stats_data();
    for (map, section, count) in [
        ("M04", "1", 7), ("M04", "2", 6), ("M05", "1", 8),
        ("M05", "2", 9), ("M05", "3", 10),
    ] {
        let scn = crate::openpal3::loaders::scn_loader::scn_load_from_file(
            assets.vfs(), format!("/scene/{map}/{section}.scn"), crate::GameType::PAL3,
        );
        let boxes: Vec<_> = scn.nodes.iter().filter(|n| n.node_type == 41).collect();
        assert_eq!(boxes.len(), count);
        with_scene(&assets, map, section, |scene| {
            for node in &boxes {
                let pos = node.position;
                let (x, z) = scene.nav().cell_at(0, &pos).unwrap();
                assert!(scene.nav().box_at(0, x, z), "{map}/{section} #{}", node.index);
                // Just inside the old 44 x 56 proximity test, off the footprint.
                let miss = Vec3::new(pos.x + 43., pos.y, pos.z + 55.);
                assert_eq!(scene.collect_floating_chests(miss), 0);
                assert_eq!(scene.collect_floating_chests(pos), 1);
                assert_eq!(scene.collect_floating_chests(pos), 0);
                assert!(!scene.nav().box_at(0, x, z));
                let reward = (node.ladder_nav_coord1.0, node.ladder_nav_coord2.0);
                let grants = scene.take_pickup_rewards();
                assert_eq!(grants, [reward]);
                let (rows, sounds) = crate::openpal3::states::pickup::PickupSource::FloatingChest
                    .apply(&mut save, &data, grants);
                let mut expected = Vec::new();
                if reward.0 > 0 {
                    let name = &data.item(reward.0 as u32).unwrap().name;
                    expected.push(format!("获得 {name} ×1"));
                }
                if reward.1 > 0 {
                    expected.push(format!("得到{}文钱", reward.1));
                }
                assert!(!expected.is_empty(), "{map}/{section} {reward:?}");
                assert_eq!(rows, expected);
                assert_eq!(sounds, rows.len());
                money += reward.1;
            }
            scene.snapshot_mechanisms(&mut save);
        });
        with_scene(&assets, map, section, |scene| {
            scene.restore_mechanisms(&save);
            for node in &boxes {
                assert_eq!(scene.collect_floating_chests(node.position), 0);
            }
            assert!(scene.take_pickup_rewards().is_empty());
        });
    }
    assert_eq!(money, 820);
    assert_eq!(save.money(), money);
}
