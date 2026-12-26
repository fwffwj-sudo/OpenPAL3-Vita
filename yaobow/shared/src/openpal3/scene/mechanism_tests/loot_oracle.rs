//! Optional local PAL3 1.04 comparison. Only the selected object and its NAV are
//! installed, as in the isolated PC runs. See docs/reverse/MECHANISMS_PICKUPS.md.
use super::*;
use crate::openpal3::{comdef::IScnSceneComponent, scene::mechanism_tests::UnusedFactory};
use radiance::scene::CoreEntity;
use serde::Deserialize;

fn loot_assets() -> Rc<AssetManager> {
    let path = std::env::var("PAL3_ASSET_PATH").expect("PAL3_ASSET_PATH");
    Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(std::path::Path::new(&path), None)),
    ))
}

#[derive(Deserialize)]
struct Case {
    target: (String, String, u16),
    status: String,
    kind: u16,
    #[serde(default)]
    layer: usize,
    #[serde(default)]
    position: [f32; 3],
    #[serde(default)]
    display: [f32; 3],
    #[serde(default)]
    end: [f32; 3],
    #[serde(default)]
    overlay: Vec<(i32, i32)>,
    #[serde(default)]
    hz: u32,
    #[serde(default)]
    step: u32,
    #[serde(default)]
    events: Vec<serde_json::Value>,
    edge: [(f32, f32, bool); 2],
    #[serde(default)]
    bag: Vec<(i32, i32)>,
    #[serde(default)]
    money: i32,
    #[serde(default)]
    xp: i32,
}

fn replay(assets: &Rc<AssetManager>, case: &Case) -> Result<(), String> {
    let (map, sub, id) = &case.target;
    let root = assets.load_scn(map, sub);
    let component = root.get_component(IScnSceneComponent::uuid()).unwrap();
    let component = component.query_interface::<IScnSceneComponent>().unwrap();
    let scene = component.inner::<ScnScene>();
    let node = scene
        .scn_file
        .nodes
        .iter()
        .find(|n| n.index == *id)
        .unwrap();
    assert_eq!(node.node_type, case.kind);
    scene.mechanisms.borrow_mut().retain(|m| m.id == *id);
    let entity = scene.load_object(node).unwrap();
    root.add_entity(entity.clone());
    let role = CoreEntity::create("ROLE_0".into(), true);
    root.add_entity(role.clone());
    let start = Vec3::new(case.position[0], case.display[1], case.position[2]);
    scene.set_mechanism_player(Some((role.clone(), case.layer)));
    for &(x, z, accepted) in &case.edge {
        let position = Vec3::new(x, start.y, z);
        role.transform()
            .borrow_mut()
            .set_position(&position)
            .look_at(&Vec3::new(node.position.x, start.y, node.position.z));
        if scene.pal3_f_target(case.layer, &position) != accepted.then_some(*id) {
            return Err(format!(
                "F boundary ({x}, {z}), expected hit={accepted}, size={:?}",
                ScnScene::interaction_size(&entity)
            ));
        }
    }
    // These probes isolate the selection function. A real route requires
    // a valid starting cell, which the other 13 static NAVs do not supply.
    if case.status == "no_start" {
        return Ok(());
    }
    role.transform()
        .borrow_mut()
        .set_position(&start)
        .look_at(&Vec3::new(node.position.x, start.y, node.position.z));
    let selected = scene.pal3_f_target(case.layer, &start);
    if case.status == "inactive" {
        assert_eq!(selected, None);
        return Ok(());
    }
    if selected != Some(*id) {
        return Err(format!("selection {selected:?}"));
    }
    let mut cells: Vec<_> = scene
        .nav
        .box_cells
        .borrow()
        .keys()
        .map(|&(_, x, z)| (x, z))
        .collect();
    cells.sort_by_key(|&(x, z)| (z, x));
    if cells != case.overlay {
        return Err(format!(
            "overlay {cells:?} expected {:?} bounds {:?} rotation {:?}",
            case.overlay,
            ScnScene::object_bounds(&entity),
            node.rotation
        ));
    }
    let expected_proc = (node.sce_proc_id != 0).then_some(node.sce_proc_id);
    if scene.interact_mechanism(case.layer, &start) != Some(expected_proc) {
        return Err("F not accepted".into());
    }
    let mut actual = BTreeMap::new();
    let mut sounds = vec![];
    let mut money = 0;
    let mut xp = 0;
    let mut reward_tick = 0;
    let mut rolls = 0;
    for tick in 1..=case.step + 2 {
        // Success roll and completion of the actor action are controlled
        // in the PC reference. Model playback uses its own real duration.
        scene.update_mechanisms_with_roll(1. / case.hz as f32, || {
            rolls += 1;
            0
        });
        for sound in scene.take_mechanism_sounds() {
            sounds.push((tick, sound));
        }
        for reward in scene.take_chest_rewards() {
            xp += reward.experience;
        }
        for (item, amount) in scene.take_pickup_rewards() {
            if item != 0 {
                *actual.entry(item).or_insert(0) += 1;
            }
            money += amount;
            reward_tick = tick;
        }
    }
    let expected = case.bag.iter().copied().collect::<BTreeMap<_, _>>();
    // Compare to the request in the x86 trace, without assuming a common
    // animation duration or deriving the sound tick from the reward tick.
    let mut expected_sounds = vec![];
    let mut award_count = 0;
    for event in case.events.iter().filter(|e| e[1] == "audio") {
        let tick = u32::try_from(event[0].as_u64().unwrap()).unwrap();
        match event[2].as_str().unwrap() {
            "wa006" if tick == reward_tick => award_count += 1,
            name => expected_sounds.push((tick, name.to_owned())),
        }
    }
    if award_count != actual.values().sum::<i32>() + i32::from(money > 0) {
        return Err(format!(
            "expected {award_count} gain requests, got rewards {actual:?}, {money}"
        ));
    }
    let end = role.transform().borrow().position();
    let error = (end.x - case.end[0]).hypot(end.z - case.end[2]);
    if reward_tick != case.step
        || sounds != expected_sounds
        || actual != expected
        || money != case.money
        || xp != case.xp
        || error > 0.002
        || rolls != i32::from(case.kind == 26)
        || scene.mechanism_input_locked()
        || entity.visible() != (case.kind == 26)
    {
        return Err(format!(
            "outcome {reward_tick}/{} {sounds:?} {actual:?} {money} {xp} end=({}, {}) vs {:?} diff={error} notices={:?}",
            case.step,
            end.x,
            end.z,
            case.end,
            scene.take_mechanism_notices()
        ));
    }
    if cells
        .iter()
        .any(|&(x, z)| scene.nav.box_at(case.layer, x, z) != (case.kind == 26))
    {
        return Err("footprint after award".into());
    }
    Ok(())
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_LOOT_ORACLE (local pc-loot-30.json or pc-loot-60.json)"]
fn shipped_loot_against_pc() {
    let file = std::env::var("PAL3_LOOT_ORACLE").expect("PAL3_LOOT_ORACLE");
    let cases: Vec<Case> = serde_json::from_reader(std::fs::File::open(file).unwrap()).unwrap();
    let assets = loot_assets();
    let mut counts = [0; 3];
    let mut failed = 0;
    let mut seen = HashSet::new();
    let hz = cases.iter().find(|c| c.status == "awarded").unwrap().hz;
    assert!(matches!(hz, 30 | 60));
    for case in cases {
        assert!(
            seen.insert(case.target.clone()),
            "duplicate {:?}",
            case.target
        );
        counts[match case.status.as_str() {
            "awarded" => 0,
            "inactive" => 1,
            "no_start" => 2,
            other => panic!("{other}"),
        }] += 1;
        assert_eq!(case.hz, hz);
        if let Err(message) = replay(&assets, &case) {
            eprintln!("difference {:?} type {} {message}", case.target, case.kind);
            failed += 1;
        }
    }
    assert_eq!(counts, [875, 1, 13]);
    assert_eq!(failed, 0);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; M17/3 PC 420cd0 and 425f40"]
fn shipped_m17_open_chest_still_wins_the_f_selection() {
    let assets = loot_assets();
    for (hz, open_step, pickup_step) in [(30, 25, 24), (60, 48, 46)] {
        let root = assets.load_scn("M17", "3");
        let component = root.get_component(IScnSceneComponent::uuid()).unwrap();
        let component = component.query_interface::<IScnSceneComponent>().unwrap();
        let scene = component.inner::<ScnScene>();
        scene
            .mechanisms
            .borrow_mut()
            .retain(|m| matches!(m.id, 9 | 25));
        for node in scene
            .scn_file
            .nodes
            .iter()
            .filter(|n| matches!(n.index, 9 | 25))
        {
            root.add_entity(scene.load_object(node).unwrap());
        }
        let role = CoreEntity::create("ROLE_0".into(), true);
        root.add_entity(role.clone());
        let start = Vec3::new(-411.52759, 0.9999578, -1262.76770);
        role.transform().borrow_mut().set_position(&start);
        scene.set_mechanism_player(Some((role.clone(), 0)));
        let dt = 1. / hz as f32;
        assert_eq!(scene.pal3_f_target(0, &start), Some(9));
        assert_eq!(scene.interact_mechanism(0, &start), Some(None));
        for i in 1..=open_step {
            scene.update_mechanisms_with_roll(dt, || 0);
            assert_eq!(
                scene.mechanism_input_locked(),
                i < open_step,
                "open {hz} tick {i}"
            );
        }
        let mut items = scene
            .take_pickup_rewards()
            .into_iter()
            .map(|t| t.0)
            .collect::<Vec<_>>();
        items.sort_unstable();
        assert_eq!(items, [6107, 6207, 6217, 6231, 6530, 8125]);
        let front = role.transform().borrow().position();
        assert!((front.x + 445.91873).abs() < 0.001 && (front.z + 1237.15881).abs() < 0.001);
        assert_eq!(scene.pal3_f_target(0, &front), Some(25));
        role.transform().borrow_mut().set_position(&start);
        assert_eq!(scene.pal3_f_target(0, &start), Some(9));
        scene.take_mechanism_sounds();
        assert_eq!(scene.interact_mechanism(0, &start), None);
        assert!(!scene.mechanism_input_locked());
        assert!(scene.update_mechanisms(dt).is_empty());
        assert!(scene.take_mechanism_sounds().is_empty());
        assert!(scene.take_pickup_rewards().is_empty());
        scene.set_mechanism_active(9, false);
        assert_eq!(scene.pal3_f_target(0, &start), Some(25));
        assert_eq!(scene.interact_mechanism(0, &start), Some(None));
        for i in 1..=pickup_step + 1 {
            scene.update_mechanisms(dt);
            assert_eq!(
                scene.take_pickup_rewards(),
                if i == pickup_step {
                    vec![(6532, 0)]
                } else {
                    vec![]
                },
                "item {hz} tick {i}"
            );
        }
    }
}

// The 13 cases with no static NAV start in pc-sweep.json. These expected
// grants come from independent object completion (pc-ledger.json). Starting
// at the claim step says nothing about the reachability of the original cell.
#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_loot_without_static_start_grants_once_across_restore() {
    let assets = loot_assets();
    let data = assets.stats_data();
    for (map, block, id, item) in [
        ("m08", "1a", 37, 6209),
        ("m11", "2", 64, 84111),
        ("M15", "c1", 8, 6222),
        ("M16", "3", 19, 6219),
        ("M16", "1", 24, 6207),
        ("M16", "1", 29, 6212),
        ("M16", "4", 17, 6209),
        ("M16", "4", 18, 6212),
        ("M16", "5", 18, 6209),
        ("Q08", "qn09", 1, 6206),
        ("Q08", "q08", 19, 6217),
        ("Q08", "q08", 20, 6223),
        ("Q09", "fn05", 1, 6405),
    ] {
        let mut saved = PersistentState::new("OpenPAL3".into());
        let initial = saved.inventory().quantity(item as u32);
        for restoring in [false, true] {
            let root = assets.load_scn(map, block);
            let component = root
                .get_component(IScnSceneComponent::uuid())
                .unwrap()
                .query_interface::<IScnSceneComponent>()
                .unwrap();
            let scene = component.inner::<ScnScene>();
            let node = scene.scn_file.nodes.iter().find(|n| n.index == id).unwrap();
            assert_eq!(node.node_type, if item == 84111 { 41 } else { 24 });
            scene.mechanisms.borrow_mut().retain(|m| m.id == id);
            let entity = scene.load_object(node).unwrap();
            root.add_entity(entity.clone());
            if restoring {
                scene.restore_mechanisms(&saved);
                assert!(!entity.visible(), "{map}/{block} #{id}");
            }
            {
                let mut objects = scene.mechanisms.borrow_mut();
                let target = &mut objects[0];
                assert_eq!(target.pickup_claimed(), restoring);
                scene.claim_pickup(target);
                scene.claim_pickup(target);
                scene.apply_mechanism_pose(target, false);
            }
            if !restoring {
                assert_eq!(
                    scene.take_pickup_rewards(),
                    [(item, 0)],
                    "{map}/{block} #{id}"
                );
                assert!(saved.grant_world_item(item, &data), "{map}/{block} #{id}");
                scene.snapshot_mechanisms(&mut saved);
                saved = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
            }
            assert!(!entity.visible());
            assert!(scene.take_pickup_rewards().is_empty());
            assert!(scene.take_mechanism_sounds().is_empty());
            assert_eq!(saved.inventory().quantity(item as u32), initial + 1);
        }
    }
}

// PC 41dd88 -> 420e50 (gbRay::IsColOBB_H) -> 417ac0. These are the
// post-selection samples. No window input or device tap is synthesized.
#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_cross_layer_pickup_walks_on_the_actor_map_after_a_pc_ray_hit() {
    let assets = loot_assets();
    // SCN, object, player layer, reward, start XZ, (award tick, end XZ) at 30/60 Hz.
    #[rustfmt::skip]
    let samples = [
        ("m08", "1a", 37, 1, 6209, (462.396179, 161.642944), [(19, (519.396179, 142.642944)), (37, (519.396179, 142.642944))]),
        ("m11", "2", 64, 0, 84111, (1526.10144, -911.788208), [(30, (1466.10144, -915.788208)), (58, (1466.10144, -915.788208))]),
        ("M15", "c1", 8, 1, 6222, (-366.257996, 725.053894), [(19, (-425.257996, 717.053894)), (37, (-425.257996, 717.053894))]),
        ("Q08", "qn09", 1, 0, 6206, (-57.4385529, 58.4734955), [(2, (-60.5138206, 59.7595177)), (4, (-62.0514488, 60.402523))]),
        ("Q08", "q08", 19, 1, 6217, (16.729248, -2166.17139), [(19, (-0.0432128906, -2108.90674)), (37, (-0.0432128906, -2108.90674))]),
        ("Q08", "q08", 20, 1, 6223, (1948.72925, 53.8286133), [(3, (1954.0625, 49.8286133)), (5, (1954.06274, 49.8286133))]),
        ("Q09", "fn05", 1, 0, 6405, (-49.2215729, 97.0314255), [(6, (-65.1146164, 102.05027)), (12, (-66.7039337, 102.552155))]),
    ];
    for (map, block, id, layer, item, (x, z), trials) in samples {
        for (hz, (award, (end_x, end_z))) in [30, 60].into_iter().zip(trials) {
            let root = assets.load_scn(map, block);
            let component = root
                .get_component(IScnSceneComponent::uuid())
                .unwrap()
                .query_interface::<IScnSceneComponent>()
                .unwrap();
            let scene = component.inner::<ScnScene>();
            let node = scene.scn_file.nodes.iter().find(|n| n.index == id).unwrap();
            scene.mechanisms.borrow_mut().retain(|m| m.id == id);
            let entity = scene.load_object(node).unwrap();
            root.add_entity(entity.clone());
            let player = CoreEntity::create("ROLE_0".into(), true);
            root.add_entity(player.clone());
            let start = Vec3::new(x, 0., z);
            player
                .transform()
                .borrow_mut()
                .set_position(&start)
                .look_at(&Vec3::new(node.position.x, 0., node.position.z));
            scene.set_mechanism_player(Some((player.clone(), layer)));
            assert_eq!(scene.pal3_f_target(layer, &start), None);
            assert_eq!(scene.interact_mechanism(layer, &start), None);
            let authored = usize::from(scene.mechanisms.borrow()[0].layer);
            assert_ne!(authored, layer);
            let target = crate::openpal3::scene::ClickTarget::Object(id);
            assert!(scene.click_position(authored, target).is_none());
            assert!(scene.click_position(layer, target).is_some());
            // These timings start *after* the PC ray hit. The field pointer
            // still routes around a blocked ledge first (Q08/q08 #20).
            assert_eq!(scene.interact_with_mechanism(layer, &start, Some(id)), Some(None));
            assert!(scene.mechanism_input_locked(), "{map}/{block} #{id}");
            for tick in 1..=award + 1 {
                assert!(scene.update_mechanisms(1. / hz as f32).is_empty());
                let expected = if tick == award {
                    vec![(item, 0)]
                } else {
                    vec![]
                };
                assert_eq!(
                    scene.take_pickup_rewards(),
                    expected,
                    "{map}/{block} #{id} {hz}Hz {tick}"
                );
                let sounds = scene.take_mechanism_sounds();
                if item == 84111 && matches!((hz, tick), (30, 20) | (60, 38)) {
                    assert_eq!(sounds, ["wg011"]);
                } else {
                    assert!(sounds.is_empty());
                }
            }
            let end = player.transform().borrow().position();
            assert!(
                (end.x - end_x).hypot(end.z - end_z) <= 0.002,
                "{map}/{block} #{id} {hz}Hz {end:?}"
            );
            assert!(!scene.mechanism_input_locked());
            assert!(!entity.visible());
        }
    }
}
