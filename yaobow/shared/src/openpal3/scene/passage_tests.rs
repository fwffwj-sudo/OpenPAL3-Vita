//! Exercise layer strips with actual PAL3 ground cells and restored objects.
use super::*;
use crate::openpal3::comdef::IScnSceneComponent;
use mini_fs::StoreExt;
use std::path::Path;

const SIDES: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the M11/1 gate models"]
fn shipped_stone_gates_block_independently_until_their_plates_release_them() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let root = assets.load_scn_deferred("M11", "1");
    let comp = root.get_component(IScnSceneComponent::uuid()).unwrap()
        .query_interface::<IScnSceneComponent>().unwrap();
    let scene = comp.inner::<ScnScene>();
    scene.load_objects_for_test();
    // The original footprints extend across the path on the indicated
    // layer. Test a walkable NAV cell under each rotated stone.
    let gates = [
        (8, 1, (295, 498), 67), (14, 1, (490, 443), 68),
        (20, 0, (426, 229), 80), (26, 1, (432, 114), 69),
        (32, 0, (181, 84), 74), (38, 1, (92, 214), 71),
        (44, 1, (367, 469), 68),
    ];
    let check = |opened| {
        for (i, &(id, layer, cell, _)) in gates.iter().enumerate() {
            assert_eq!(scene.walk_cell_center(layer, cell).is_some(), i < opened, "gate {id}");
            assert_eq!(scene.get_root_object(id.into()).unwrap().visible(), i >= opened);
        }
    };
    check(0);
    for (i, &(id, _, _, cells)) in gates.iter().enumerate() {
        assert_eq!(scene.nav.box_cells.borrow().values().filter(|v| v.contains(&id)).count(),
                   cells, "gate {id}");
        scene.set_mechanism_active(id, false);
        check(i + 1);
        let mut save = PersistentState::new("stone-gates".into());
        scene.snapshot_mechanisms(&mut save);
        scene.set_mechanism_active(id, true);
        check(i);
        scene.restore_mechanisms(&save);
        check(i + 1);
    }
}

// Reaching an adjacent cell is insufficient. Walk six cells clear of
// the landing with the director's latch rule: we may leave a strip,
// but entering it again from ordinary ground would change layers.
fn exits_strip(scene: &ScnScene, layer: usize, start: Vec3) -> bool {
    let origin = scene.nav.cell_at(layer, &start).unwrap();
    let mut seen = vec![origin];
    let mut i = 0;
    while i < seen.len() {
        let (x, z) = seen[i];
        let from = if i == 0 { start } else { scene.walk_cell_center(layer, (x, z)).unwrap() };
        let latched = scene.test_nav_layer_trigger(layer, &from);
        if !latched && (x - origin.0).abs().max((z - origin.1).abs()) >= 6 {
            return true;
        }
        for (dx, dz) in SIDES {
            let next = (x + dx, z + dz);
            if !seen.contains(&next)
                && let Some(to) = scene.walk_cell_center(layer, next)
                && (latched || !scene.test_nav_layer_trigger(layer, &to))
                && scene.nav.cell_at(layer, &scene.walk_player(layer, from, to)) == Some(next)
            {
                seen.push(next);
            }
        }
        i += 1;
    }
    false
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the original switch doors"]
fn shipped_switch_doors_block_while_closed_and_restore_passability() {
    fn can_reach_mountain_exit(scene: &ScnScene) -> bool {
        let start = (106, 176); // ladder 3
        let mut queued = VecDeque::from([start]);
        let mut seen = HashSet::from([start]);
        while let Some((x, z)) = queued.pop_front() {
            let from = scene.walk_cell_center(0, (x, z)).unwrap();
            if scene.test_nav_trigger(0, &from) == Some(2030) { return true; }
            for (dx, dz) in SIDES {
                let next = (x + dx, z + dz);
                if !seen.contains(&next)
                    && let Some(to) = scene.walk_cell_center(0, next)
                    && (to.y - from.y).abs() <= 45.
                    && scene.nav.cell_at(0, &scene.walk_player(0, from, to)) == Some(next)
                {
                    queued.push_back(next);
                    seen.insert(next);
                }
            }
        }
        false
    }
    let assets = crate::openpal3::ui_art::fixture::shipped();
    for (map, block, ids) in [
        ("M06", "2", &[25][..]), ("M09", "3", &[3]), ("M11", "2", &[13]),
        ("M15", "2", &[6, 10]), ("M17", "3", &[3, 4]), ("M24", "1", &[10, 12, 14]),
    ] {
        let root = assets.load_scn_deferred(map, block);
        let comp = root.get_component(IScnSceneComponent::uuid()).unwrap()
            .query_interface::<IScnSceneComponent>().unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        let mut closed = PersistentState::new("closed".into());
        scene.snapshot_mechanisms(&mut closed);
        for &id in ids {
            scene.restore_mechanisms(&closed);
            let cells: Vec<_> = scene.nav.box_cells.borrow().iter()
                .filter_map(|(p, objects)| objects.contains(&id).then_some(*p)).collect();
            let label = format!("{map}/{block} #{id}");
            assert!(!cells.is_empty(), "{label}");
            let check = |blocked| {
                assert!(cells.iter().all(|&(l,x,z)| scene.nav.box_at(l,x,z) == blocked), "{label}");
            };
            check(true);
            if map == "M11" {
                assert_eq!(cells.len(), 34);
                assert!(!can_reach_mountain_exit(scene));
            }
            let manual = scene.mechanisms.borrow().iter().find(|m| m.id == id).unwrap().mode() == 0;
            if manual {
                // Exercise the same manual transition used after reaching
                // the interaction point, including a mid-clip save.
                let mut objects = scene.mechanisms.borrow_mut();
                let door = objects.iter_mut().find(|m| m.id == id).unwrap();
                door.begin_switch_action();
                door.state.animation_time = Some(0.);
                scene.apply_mechanism_pose(door, false);
                check(true);
            } else {
                scene.trigger_mechanism(id);
                check(false);
            }
            let mut moving = PersistentState::new("moving".into());
            scene.snapshot_mechanisms(&mut moving);
            scene.restore_mechanisms(&closed);
            check(true);
            scene.restore_mechanisms(&moving);
            check(manual);
            scene.update_mechanisms(30.);
            check(false);
            if map == "M11" { assert!(can_reach_mountain_exit(scene)); }
            let mut opened = PersistentState::new("opened".into());
            scene.snapshot_mechanisms(&mut opened);
            // Simulate an older save with the switch byte only.
            let mut states = opened.mechanism_states(map, block).unwrap().clone();
            states.get_mut(&id).unwrap().floor_passable = None;
            opened.set_mechanism_states(map, block, states);
            scene.restore_mechanisms(&closed);
            check(true);
            scene.restore_mechanisms(&opened);
            check(false);
        }
        root.unload();
    }
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_progress_layer_routes() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let (mut packs, mut scenes, mut multi, mut maps) = (0, 0, 0, 0);
    let (mut strips, mut cells, mut entries, mut crossings) = (0, 0, 0, 0);
    let mut missing = vec![];
    let mut unsafe_landings = vec![];
    for item in std::fs::read_dir(Path::new(&path).join("scene")).unwrap() {
        let item = item.unwrap().path();
        if !item.extension().is_some_and(|e| e.eq_ignore_ascii_case("cpk")) {
            continue;
        }
        let name = item.file_stem().unwrap().to_str().unwrap();
        packs += 1;
        for file in assets.vfs().entries(format!("/scene/{name}")).unwrap() {
            let file = file.unwrap();
            let path = Path::new(&file.name);
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("scn")) {
                continue;
            }
            let block = path.file_stem().unwrap().to_str().unwrap();
            scenes += 1;
            let core = assets.load_scn_deferred(name, block);
            let component = core.get_component(IScnSceneComponent::uuid()).unwrap()
                .query_interface::<IScnSceneComponent>().unwrap();
            let scene = component.inner::<ScnScene>();
            if scene.nav.layer_count() < 2 {
                continue;
            }
            multi += 1;
            assert_eq!(scene.nav.layer_count(), 2);
            let before = strips;
            for (layer, map) in scene.nav.nav_file.maps.iter().enumerate() {
                let Some(triggers) = &map.layer_triggers else { continue };
                let other = 1 - layer;
                for (n, t) in triggers.iter().enumerate() {
                    let (x1, z1) = t.nav_coord_min;
                    let (x2, z2) = t.nav_coord_max;
                    if (x1, z1, x2, z2) == (0, 0, 0, 0) {
                        continue;
                    }
                    if strips == before {
                        scene.load_objects_for_test();
                        scene.restore_mechanisms(&PersistentState::new("passage-audit".into()));
                    }
                    strips += 1;
                    let mut reached = false;
                    for z in z1..=z2 {
                        for x in x1..=x2 {
                            let Some(p) = scene.walk_cell_center(layer, (x, z)) else { continue };
                            cells += 1;
                            assert!(scene.layer_landing(layer, p, Vec3::new_zeros()).is_none());
                            // These approaches previously found an unrelated
                            // path 84-212 units below the bridge.
                            let wrong_way = match (name.to_ascii_lowercase().as_str(), block, layer, x, z) {
                                ("m03", "1", 1, 6, 3) | ("m20", "1", 1, 4, 4) => Some(Vec3::new(0., 0., 1.)),
                                ("m22", "6", 1, 474, 5) => Some(Vec3::new(-1., 0., 0.)),
                                _ => None,
                            };
                            if let Some(dir) = wrong_way {
                                assert!(scene.layer_landing(layer, p, dir).is_none());
                            }
                            assert!(scene.test_nav_layer_trigger(layer, &p));
                            for (dx, dz) in SIDES.into_iter().chain([(1, 1), (1, -1), (-1, 1), (-1, -1)]) {
                                let Some(start) = scene.walk_cell_center(layer, (x - dx, z - dz)) else {
                                    continue;
                                };
                                if scene.test_nav_layer_trigger(layer, &start) {
                                    continue;
                                }
                                let dir = Vec3::new(dx as f32, 0., dz as f32);
                                let dir = Vec3::scalar_mul(1. / dir.norm(), &dir);
                                // Include the edges and corners at which a diagonal step
                                // used to land on the two-cell island in M22/3.
                                const OFFSETS: [f32; 5] = [-5.75, -3., 0., 3., 5.75];
                                for (ox, oz) in OFFSETS.into_iter().flat_map(|a| OFFSETS.map(|b| (a, b))) {
                                    let offset = Vec3::new(ox, 0., oz);
                                    let at = scene.walk_player(
                                        layer, Vec3::add(&start, &offset), Vec3::add(&p, &offset),
                                    );
                                    if !scene.test_nav_layer_trigger(layer, &at) {
                                        continue;
                                    }
                                    entries += 1;
                                    let Some(dest) = scene.layer_landing(layer, at, dir) else { continue };
                                    let q = scene.nav.point_at(other, &dest).unwrap();
                                    if q.distance_to_border == 0 || q.height != dest.y
                                        || (q.height - at.y).abs() > 45.
                                        || !exits_strip(scene, other, dest)
                                    {
                                        unsafe_landings.push(format!(
                                            "{name}/{block} L{layer} {x},{z} via {dx},{dz} offset {ox},{oz} at {dest:?}"
                                        ));
                                    } else {
                                        reached |= ox == 0. && oz == 0.;
                                        crossings += 1;
                                    }
                                }
                            }
                        }
                    }
                    if !reached {
                        missing.push(format!("{name}/{block} layer {layer} strip {n}"));
                    }
                }
            }
            maps += usize::from(strips > before);
        }
    }
    eprintln!("{packs} packs, {scenes} scenes, {multi} dual, {maps} maps, {strips} strips, {cells} cells, {entries} entries, {crossings} crossings");
    assert!(entries > 45_000 && crossings > 32_000);
    assert_eq!((packs, scenes, multi, maps, strips, cells), (41, 533, 43, 28, 116, 665));
    assert!(unsafe_landings.is_empty(), "{} unsafe: {:?}", unsafe_landings.len(),
            &unsafe_landings[..unsafe_landings.len().min(5)]);
    assert!(missing.is_empty(), "no safe entry: {missing:?}");
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_progress_scripted_exit_locks_survive_restore() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    for (map, block, id, pid) in [
        ("M15", "a", 1, 2036),
        ("M17", "1", 8, 2099),
        ("M17", "10", 2, 196),
        ("M20", "5", 3, 2048),
        ("M23", "5", 12, 2051),
        ("Q09", "f", 21, 1006),
    ] {
        let core = assets.load_scn_deferred(map, block);
        let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
            .query_interface::<IScnSceneComponent>().unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        let mut state = PersistentState::new("exit".into());
        scene.restore_mechanisms(&state);
        let node = scene.scn_file.nodes.iter().find(|n| n.index == id).unwrap();
        assert_eq!(node.active, 0);
        let layer = usize::from(node.nav_layer);
        let (x, z) = node.nav_trigger_coord_min;
        let origin = scene.nav_min_coord(layer);
        let p = Vec3::new(origin.x + 12. * x as f32 + 6., 0., origin.z + 12. * z as f32 + 6.);
        let check = |enabled: bool| {
            assert_eq!(
                scene.test_nav_trigger(layer, &p), enabled.then_some(pid),
                "{map}/{block} gate {id}"
            );
        };
        check(false);
        for active in [true, false, true] {
            scene.set_mechanism_active(id, active);
            check(active);
            scene.snapshot_mechanisms(&mut state);
            scene.set_mechanism_active(id, !active);
            check(!active);
            scene.restore_mechanisms(&state);
            check(active);
        }
    }
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_rare_exits_armed_disabled_and_restored() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    for (name, block, kind, expected) in [
        ("M06", "2", 6, 15), ("Q03", "n03", 0x100, 1), ("M22", "3", 35, 1),
    ] {
        let core = assets.load_scn_deferred(name, block);
        let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
            .query_interface::<IScnSceneComponent>().unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        let mut saved = PersistentState::new("exits".into());
        scene.restore_mechanisms(&saved);
        let mut count = 0;
        for n in &scene.scn_file.nodes {
            if n.node_type != kind || n.sce_proc_id == 0 { continue; }
            let layer = usize::from(n.nav_layer);
            let (x1, z1) = n.nav_trigger_coord_min;
            let (x2, z2) = n.nav_trigger_coord_max;
            let point = (x1..=x2).find_map(|x| {
                (z1..=z2).find_map(|z| scene.walk_cell_center(layer, (x, z)))
            }).unwrap();
            let check = |active| {
                assert_eq!(scene.test_nav_trigger(layer, &point),
                    if active { Some(n.sce_proc_id) } else { None },
                    "{name}/{block} node {}", n.index);
            };
            check(true);
            scene.set_mechanism_active(n.index, false);
            check(false);
            scene.snapshot_mechanisms(&mut saved);
            scene.set_mechanism_active(n.index, true);
            check(true);
            scene.restore_mechanisms(&saved);
            check(false);
            scene.set_mechanism_active(n.index, true);
            count += 1;
        }
        assert_eq!(count, expected);
    }
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_area_triggers_use_layer_active_state_and_remaining_count() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    for (name, block, id, pid, cell) in [
        ("M24", "1", 52, 500, (52, 40)),
        ("Q01", "1n04", 1, 1417, (18, 8)),
        ("Q01", "1n04b", 2, 1417, (17, 8)),
        ("Q01", "1n04c", 3, 1417, (17, 8)),
        ("Q01", "1n04d", 4, 1417, (18, 8)),
        ("Q01", "yn09a", 3, 1002, (6, 4)),
        ("Q05", "n09", 3, 1405, (22, 12)),
        ("Q06", "q06", 21, 629, (189, 183)),
        ("Q08", "qn10", 2, 1043, (14, 13)),
        ("Q08", "qn08a", 3, 1416, (8, 16)),
        ("Q08", "qn08", 4, 1416, (8, 16)),
    ] {
        let core = assets.load_scn_deferred(name, block);
        let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
            .query_interface::<IScnSceneComponent>().unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        let mut save = PersistentState::new("areas".into());
        scene.restore_mechanisms(&save);
        let pos = scene.walk_cell_center(0, cell).unwrap();
        let target = ClickTarget::Area(id);
        if pid == 1043 {
            assert!(scene.activate_area(0, &pos, None).is_none());
            assert!(scene.click_position(0, target).is_none());
            scene.set_mechanism_active(id, true);
        }
        assert!(scene.activate_area(1, &pos, None).is_none());
        assert!(scene.activate_area(0, &pos, Some(id + 1)).is_none());
        assert!(scene.click_position(1, target).is_none());
        let anchor = scene.click_position(0, target).unwrap();
        assert!(scene.click_route(0, pos, target, anchor).unwrap().is_empty());
        // Release after a script disables the box must be harmless.
        scene.set_mechanism_active(id, false);
        assert_eq!(scene.activate_click(0, pos, target), None);
        scene.set_mechanism_active(id, true);
        assert_eq!(scene.activate_click(0, pos, target), Some(pid));
        scene.snapshot_mechanisms(&mut save);
        scene.set_mechanism_active(id, pid == 500);
        scene.restore_mechanisms(&save);
        assert_eq!(scene.activate_area(0, &pos, None), (pid != 500).then_some(pid));
    }
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_switch_and_platform_click_routes() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let mut totals = [0usize; 4];
    let mut approaches = 0;
    let mut modes = [0usize; 3];
    let mut failures = Vec::new();
    for item in std::fs::read_dir(Path::new(&path).join("scene")).unwrap() {
        let item = item.unwrap().path();
        if !item.extension().is_some_and(|e| e.eq_ignore_ascii_case("cpk")) { continue; }
        let name = item.file_stem().unwrap().to_str().unwrap();
        for file in assets.vfs().entries(format!("/scene/{name}")).unwrap() {
            let file = file.unwrap();
            let path = Path::new(&file.name);
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("scn")) { continue; }
            let block = path.file_stem().unwrap().to_str().unwrap();
            let core = assets.load_scn_deferred(name, block);
            let component = core.get_component(IScnSceneComponent::uuid()).unwrap()
                .query_interface::<IScnSceneComponent>().unwrap();
            let scene = component.inner::<ScnScene>();
            if !scene.scn_file.nodes.iter().any(|n| matches!(n.node_type, 5 | 23)) { continue; }
            scene.load_objects_for_test();
            scene.restore_mechanisms(&PersistentState::new("access".into()));
            for m in scene.mechanisms.borrow().iter().filter(|m| matches!(m.kind, 5 | 23)) {
                let target = ClickTarget::Object(m.id);
                let layer = usize::from(m.layer);
                let anchor = scene.click_position(layer, target);
                let node = scene.scn_file.nodes.iter().find(|n| n.index == m.id).unwrap();
                if m.kind == 23 {
                    let mode = node.ladder_nav_coord1.1 as usize;
                    modes[mode] += 1;
                    let callback = (mode != 2 && node.sce_proc_id != 0).then_some(node.sce_proc_id);
                    assert_eq!(m.completion_proc(), callback, "{name}/{block} #{}", m.id);
                }
                let usable = if m.kind == 5 {
                    node.switch_state != 0
                } else {
                    node.ladder_nav_coord1.1 == 0
                        || (node.ladder_nav_coord1.1 == 2 && node.sce_proc_id != 0)
                };
                let label = format!("{name}/{block} #{} type {} L{}", m.id, m.kind, layer);
                assert_eq!(anchor.is_some(), usable, "{label}");
                totals[usize::from(m.kind == 5) * 2 + usize::from(!usable)] += 1;
                let Some(anchor) = anchor else { continue };
                let base = scene.nav_min_coord(layer);
                let x = ((anchor.x - base.x) / 12.).floor() as i32;
                let z = ((anchor.z - base.z) / 12.).floor() as i32;
                let mut nearby = Vec::new();
                for u in x-12..=x+12 {
                    for v in z-12..=z+12 {
                        if let Some(pos) = scene.walk_cell_center(layer, (u, v)) {
                            nearby.push(((u - x).abs() + (v - z).abs(), pos));
                        }
                    }
                }
                nearby.sort_by_key(|pair| pair.0);
                let reachable = nearby.iter().take(6).any(|&(_, p)| {
                    scene.click_route(layer, p, target, anchor).is_some()
                });
                if !reachable {
                    failures.push((label.clone(), anchor, nearby.first().copied()));
                }
            }
            approaches += check_switch_approaches(scene);
            core.unload();
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(modes, [40, 22, 2]);
    assert_eq!(approaches, 40);
    assert_eq!(totals, [42, 22, 29, 5]);
}

fn check_switch_approaches(scene: &ScnScene) -> usize {
    let ids: Vec<_> = scene.mechanisms.borrow().iter()
        .filter(|m| m.can_use_switch() && m.mode() == 0)
        .map(|m| (m.id, usize::from(m.layer))).collect();
    if ids.is_empty() { return 0; }
    let mut initial = PersistentState::new("switch".into());
    scene.snapshot_mechanisms(&mut initial);
    let actor = radiance::scene::CoreEntity::create("ROLE_0".into(), true);
    scene.scene.add_entity(actor.clone());
    for &(id, layer) in &ids {
        scene.restore_mechanisms(&initial);
        scene.set_mechanism_player(Some((actor.clone(), layer)));
        let target = ClickTarget::Object(id);
        let anchor = scene.click_position(layer, target).unwrap();
        let (x, z) = scene.nav.cell_at(layer, &anchor).unwrap();
        let label = format!("{}/{} #{id}", scene.name(), scene.sub_name());
        let mut stands = Vec::new();
        for u in x-10..=x+10 {
            for v in z-10..=z+10 {
                let Some(at) = scene.walk_cell_center(layer, (u, v)) else { continue };
                if scene.click_reachable(layer, at, target, anchor) && can_step_off(scene, layer, at) {
                    stands.push(at);
                }
            }
        }
        let distance = |p: Vec3| (p.x - anchor.x).hypot(p.z - anchor.z);
        stands.sort_by(|a,b| distance(*a).total_cmp(&distance(*b)));
        assert!(!stands.is_empty(), "{label}");
        for (start, hz) in [(stands[0], 30), (*stands.last().unwrap(), 60)] {
            scene.restore_mechanisms(&initial);
            actor.transform().borrow_mut().set_position(&start);
            let switched = scene.switch_state(id);
            scene.activate_click(layer, start, target);
            assert!(scene.mechanism_input_locked(), "{label}");
            for _ in 0..hz*20 {
                scene.update_mechanisms(1. / hz as f32);
                if !scene.mechanism_input_locked() { break; }
            }
            assert!(!scene.mechanism_input_locked(), "wait {label}");
            assert_ne!(scene.switch_state(id), switched, "{label}");
            let end = actor.transform().borrow().position();
            let current = scene.mechanisms.borrow().iter().find(|m| m.id == id).unwrap().layer;
            let current = usize::from(current);
            assert!(scene.get_distance_to_border_by_scene_coord(current, &end) > 0.
                && can_step_off(scene, current, end), "{label} {hz} {start:?} -> {end:?} L{current}");
        }
    }
    ids.len()
}

fn finish_ride(scene: &ScnScene, id: u16, fps: u32) -> usize {
    for _ in 0..fps * 40 {
        scene.update_mechanisms(1. / fps as f32);
        let objects = scene.mechanisms.borrow();
        let state = objects.iter().find(|m| m.id == id).unwrap().transport().unwrap();
        if matches!(state.phase, TransportPhase::Start | TransportPhase::End) {
            assert!(state.rider.is_none() && state.approach.is_none());
            return state.waypoint;
        }
    }
    panic!("platform {}/{} #{id} did not dock", scene.name(), scene.sub_name());
}

fn can_step_off(scene: &ScnScene, layer: usize, from: Vec3) -> bool {
    SIDES.into_iter().any(|(x, z)| {
        let to = Vec3::new(from.x + x as f32 * 12., from.y, from.z + z as f32 * 12.);
        let next = scene.walk_player(layer, from, to);
        (next.x - from.x).hypot(next.z - from.z) > 5.
    })
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_platform_two_ended_routes_allow_a_return_trip() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let mut count = 0;
    for (map, block) in [
        ("M17", "2"), ("M17", "4"), ("M17", "6"), ("M17", "7"),
        ("M20", "1"), ("M20", "3"), ("M20", "4"), ("M23", "2"), ("M25", "2"),
    ] {
        let core = assets.load_scn_deferred(map, block);
        let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
            .query_interface::<IScnSceneComponent>().unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        let actor = radiance::scene::CoreEntity::create("ROLE_0".into(), true);
        scene.scene.add_entity(actor.clone());
        let ids: Vec<_> = scene.mechanisms.borrow().iter().filter(|m| m.kind == 5)
            .map(|m| (m.id, m.layer as usize)).collect();
        for (id, layer) in ids {
            count += 1;
            let label = format!("{map}/{block} #{id}");
            scene.restore_mechanisms(&PersistentState::new("ride".into()));
            scene.set_mechanism_player(Some((actor.clone(), layer)));
            let target = ClickTarget::Object(id);
            if scene.switch_state(id) == 0 {
                // Exercise the same signal as a linked type 23 switch.
                assert!(scene.click_position(layer, target).is_none());
                scene.mechanisms.borrow_mut().iter_mut().find(|m| m.id == id).unwrap()
                    .set_transport_switch(1);
                finish_ride(scene, id, 30);
            }
            let start = scene.click_position(layer, target).unwrap();
            actor.transform().borrow_mut().set_position(&start);
            for fps in [30, 60] {
                let at = actor.transform().borrow().position();
                let anchor = scene.click_position(layer, target).unwrap();
                assert!(scene.click_route(layer, at, target, anchor).is_some_and(|r| r.is_empty()),
                    "{label} at {at:?} to {anchor:?}");
                scene.activate_click(layer, at, target);
                assert!(scene.mechanism_input_locked(), "{label}");
                assert!(scene.click_position(layer, target).is_none());
                finish_ride(scene, id, fps);
                assert!(!scene.mechanism_input_locked(), "{label}");
                assert!(can_step_off(scene, layer, actor.transform().borrow().position()), "{label}");
                let dock = scene.click_position(layer, target).unwrap();
                assert_eq!(Vec3::sub(&start, &dock).norm() < 1., fps == 60, "{label}");
            }
        }
    }
    assert_eq!(count, 33);
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_platform_ocean_reaches_both_ends_and_all_ten_islands() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let core = assets.load_scn_deferred("M23", "5");
    let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
        .query_interface::<IScnSceneComponent>().unwrap();
    let scene = comp.inner::<ScnScene>();
    scene.load_objects_for_test();
    let mut save = PersistentState::new("ride".into());
    scene.restore_mechanisms(&save);
    let actor = radiance::scene::CoreEntity::create("ROLE_0".into(), true);
    scene.scene.add_entity(actor.clone());
    scene.set_mechanism_player(Some((actor.clone(), 0)));
    let target = ClickTarget::Object(1);
    // 3 and 12 are turns in open water. Keep the boarding direction until
    // reaching a real island, then choose again when the player reboards.
    let stops = [0, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 13];
    let start = scene.walk_cell_center(0, (113, 24)).unwrap();
    actor.transform().borrow_mut().set_position(&start);
    let mut back = stops;
    back.reverse();
    for (fps, route) in [(30, stops), (60, back)] {
        for &expected in &route[1..] {
            let from = actor.transform().borrow().position();
            if fps == 30 {
                scene.activate_click(0, from, target);
            } else {
                scene.interact_mechanism(0, &from);
            }
            assert!(scene.mechanism_input_locked(), "cannot board for {expected} at {from:?}");
            if expected == 4 || expected == 11 {
                for _ in 0..fps * 2 { scene.update_mechanisms(1. / fps as f32); }
                scene.snapshot_mechanisms(&mut save);
                scene.restore_mechanisms(&save);
            }
            assert_eq!(finish_ride(scene, 1, fps), expected);
            assert!(!scene.mechanism_input_locked());
            let at = actor.transform().borrow().position();
            let (x, z) = scene.nav.cell_at(0, &at).unwrap();
            assert!(scene.nav.nav_file.maps[0].map[z as usize][x as usize].distance_to_border as u8 >= 2,
                "must stand on shore, not only the moving floor at {expected} ({x},{z})");
            assert!(can_step_off(scene, 0, at));
            if expected == 13 {
                let dest = scene.walk_cell_center(0, (123, 183)).unwrap();
                assert_eq!(scene.test_nav_trigger(0, &dest), Some(1002));
                assert!(scene.click_route(0, at, ClickTarget::Ground(dest), dest).is_some());
            }
        }
    }
    let end = actor.transform().borrow().position();
    assert!(scene.click_route(0, end, ClickTarget::Ground(start), start).is_some());
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_quest_objects_have_interaction_routes() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let actor = radiance::scene::CoreEntity::create("ROLE_0".into(), true);
    let mut count = 0;
    let mut failed = Vec::new();
    for (map, block) in [
        ("M06", "1"), ("M06", "2"), ("M10", "5"), ("M15", "2"), ("M17", "10"),
        ("Q01", "x"), ("Q01", "xa"), ("Q01", "yn07"), ("Q01", "yn09"),
        ("Q06", "q06"), ("Q08", "q08"), ("Q08", "q08p"), ("Q08", "q08f"),
        ("Q13", "q13"), ("Q14", "q14"), ("Q16", "n08a"),
    ] {
        let core = assets.load_scn_deferred(map, block);
        let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
            .query_interface::<IScnSceneComponent>().unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        scene.restore_mechanisms(&PersistentState::new("access".into()));
        // The censer in Penglai and the lid at Deyang now dispatch
        // their scripts only after a push. Check the full interaction.
        for obj in scene.scn_file.nodes.iter().filter(|n| n.node_type == 11 && n.sce_proc_id != 0) {
            count += 1;
            core.add_entity(actor.clone());
            let id = obj.index;
            let layer = usize::from(obj.nav_layer);
            let target = ClickTarget::Object(id);
            let anchor = scene.click_position(layer, target).unwrap();
            let (x, z) = scene.nav.cell_at(layer, &anchor).unwrap();
            scene.set_mechanism_player(Some((actor.clone(), layer)));
            let start = match (map, id) {
                ("M06", 9) => (179, 171),
                ("Q06", 67) => (x, z - 6),
                _ => panic!("{map}/{block} #{id}"),
            };
            let at = scene.walk_cell_center(layer, start).unwrap_or_else(|| panic!("{map} {start:?}"));
            actor.transform().borrow_mut().set_position(&at);
            assert_eq!(scene.pal3_f_target(layer, &at), Some(id), "{map}");
            assert!(scene.click_route(layer, at, target, anchor).is_some_and(|r| r.is_empty()));
            assert_eq!(scene.activate_click(layer, at, target), None);
            assert!(scene.mechanism_input_locked());
            let mut calls = Vec::new();
            for _ in 0..180 {
                calls.extend(scene.update_mechanisms(1. / 30.));
                if !scene.mechanism_input_locked() { break; }
            }
            assert_eq!(calls, [obj.sce_proc_id], "{map}");
            assert!(!scene.mechanism_input_locked());
        }
        for t in scene.item_triggers.borrow().iter().filter(|t| t.sce_proc_id != 0) {
            count += 1;
            let target = ClickTarget::Item(t.id, t.sce_proc_id);
            let layer = t.layer;
            let label = format!("{map}/{block} #{} ({}) L{layer}", t.id, t.sce_proc_id);
            let entity = scene.get_root_object(t.id.into()).unwrap_or_else(|| panic!("{label}"));
            entity.set_visible(false);
            assert!(scene.click_position(layer, target).is_none(), "{label}");
            entity.set_visible(true);
            let anchor = scene.click_position(layer, target).unwrap();
            let (x, z) = scene.nav.cell_at(layer, &anchor).unwrap();
            scene.set_mechanism_player(Some((actor.clone(), layer)));
            let mut reachable = false;
            'search: for u in x - 9..=x + 9 {
                for v in z - 9..=z + 9 {
                    let Some(at) = scene.walk_cell_center(layer, (u, v)) else { continue };
                    if scene.test_item_trigger(&at) == Some(t.sce_proc_id)
                        && scene.click_route(layer, at, target, anchor).is_some_and(|r| r.is_empty())
                    {
                        reachable = true;
                        break 'search;
                    }
                }
            }
            if map == "Q08" {
                assert_eq!(layer, 1);
                assert!(scene.click_position(0, target).is_none());
                scene.set_mechanism_player(Some((actor.clone(), 0)));
                assert!(scene.test_item_trigger(&anchor).is_none());
            }
            if !reachable {
                failed.push(label);
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(count, 18);
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_all_field_role_headings_match_scn() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let (mut rooms, mut loaded, mut skipped, mut npcs, mut reflected) = (0, 0, 0, 0, 0);
    for item in std::fs::read_dir(Path::new(&path).join("scene")).unwrap() {
        let item = item.unwrap().path();
        if !item
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cpk"))
        {
            continue;
        }
        let name = item.file_stem().unwrap().to_str().unwrap();
        for file in assets.vfs().entries(format!("/scene/{name}")).unwrap() {
            let file = file.unwrap();
            let path = Path::new(&file.name);
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("scn"))
            {
                continue;
            }
            let block = path.file_stem().unwrap().to_str().unwrap();
            let core = assets.load_scn_deferred(name, block);
            let comp = core
                .get_component(IScnSceneComponent::uuid())
                .unwrap()
                .query_interface::<IScnSceneComponent>()
                .unwrap();
            let scene = comp.inner::<ScnScene>();
            rooms += 1;
            for role in &scene.scn_file.roles {
                let Some(actor) = scene.load_role(role) else {
                    skipped += 1;
                    eprintln!(
                        "unloaded {name}/{block} #{} {}/{}",
                        role.index, role.name, role.action_name
                    );
                    continue;
                };
                let m = *actor.transform().borrow().matrix();
                let (x, z) = role.facing.to_radians().sin_cos();
                assert!(
                    (m[0][2] + x).abs() < 0.00001 && (m[2][2] + z).abs() < 0.00001,
                    "{name}/{block} #{} {}° -> ({},{})",
                    role.index,
                    role.facing,
                    -m[0][2],
                    -m[2][2]
                );
                loaded += 1;
                if role.encounter_palette().is_none() {
                    npcs += 1;
                    reflected += usize::from(x.abs() > 0.00001);
                }
                actor.unload();
            }
            core.unload();
        }
    }
    eprintln!(
        "TOTAL {rooms} SCNs, {loaded} actors, {skipped} missing, {npcs} non-enemies, {reflected} with X component"
    );
    assert_eq!((rooms, loaded, skipped), (533, 2068, 0));
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_save_points_have_one_visible_marker_and_a_reachable_stand() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let mut counts = (0, 0);
    for item in std::fs::read_dir(Path::new(&path).join("scene")).unwrap() {
        let item = item.unwrap().path();
        if !item.extension().is_some_and(|e| e.eq_ignore_ascii_case("cpk")) { continue; }
        let name = item.file_stem().unwrap().to_str().unwrap();
        for file in assets.vfs().entries(format!("/scene/{name}")).unwrap() {
            let file = file.unwrap();
            let path = Path::new(&file.name);
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("scn")) { continue; }
            let block = path.file_stem().unwrap().to_str().unwrap();
            let core = assets.load_scn_deferred(name, block);
            let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
                .query_interface::<IScnSceneComponent>().unwrap();
            let scene = comp.inner::<ScnScene>();
            let markers = scene.scn_file.nodes.iter()
                .filter(|n| n.node_type == 42 && n.active != 0).count();
            if markers == 0 { continue; }
            counts.0 += 1;
            scene.load_objects_for_test();
            scene.restore_mechanisms(&PersistentState::new("point".into()));
            let player = radiance::scene::CoreEntity::create("ROLE_0".into(), true);
            let mut found = 0;
            for layer in 0..scene.nav().layer_count() {
                scene.set_mechanism_player(Some((player.clone(), layer)));
                scene.on_updating(0.);
                for pos in scene.save_points(layer) {
                    let info = format!("{name}/{block} L{layer} {pos:?}");
                    let (x, z) = scene.nav.cell_at(layer, &pos).unwrap();
                    assert!((-1..=1).any(|dx| (-1..=1).any(|dz| {
                        scene.walk_cell_center(layer, (x + dx, z + dz)).is_some_and(|p| {
                            ScnScene::within_save_point(p, pos)
                                && crate::openpal3::save_marker::on_disc(pos, p)
                                && scene.allows_saving(layer, p)
                        })
                    })), "no stand at {info}");
                    let marks = scene.save_markers.borrow();
                    assert_eq!(marks.iter().filter(|m| m.matches(layer, pos)
                        && m.root.visible()
                        && Vec3::sub(&m.root.transform().borrow().position(), &pos).norm() <= 0.1
                    ).count(), 1, "no marker at {info}");
                    found += 1;
                }
            }
            assert_eq!(found, markers, "{name}/{block}");
            counts.1 += found;
        }
    }
    assert_eq!(counts, (63, 94));
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_loot_pointer_has_a_reachable_stand() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let mut totals = [0usize; 3];
    let mut failures = Vec::new();
    for item in std::fs::read_dir(Path::new(&path).join("scene")).unwrap() {
        let item = item.unwrap().path();
        if !item.extension().is_some_and(|e| e.eq_ignore_ascii_case("cpk")) { continue; }
        let name = item.file_stem().unwrap().to_str().unwrap();
        for file in assets.vfs().entries(format!("/scene/{name}")).unwrap() {
            let file = file.unwrap();
            let path = Path::new(&file.name);
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("scn")) { continue; }
            let block = path.file_stem().unwrap().to_str().unwrap();
            let core = assets.load_scn_deferred(name, block);
            let component = core.get_component(IScnSceneComponent::uuid()).unwrap()
                .query_interface::<IScnSceneComponent>().unwrap();
            let scene = component.inner::<ScnScene>();
            if !scene.scn_file.nodes.iter().any(|n| matches!(n.node_type, 24 | 26 | 41)) {
                continue;
            }
            scene.load_objects_for_test();
            scene.restore_mechanisms(&PersistentState::new("access".into()));
            for m in scene.mechanisms.borrow().iter().filter(|m| matches!(m.kind, 24 | 26 | 41)) {
                let target = ClickTarget::Object(m.id);
                let label = format!("{name}/{block} #{} type {}", m.id, m.kind);
                let layers: Vec<_> = (0..scene.nav.layer_count()).filter_map(|layer| {
                    scene.click_position(layer, target).map(|p| (layer, p))
                }).collect();
                if !m.active {
                    assert!(layers.is_empty(), "{label}");
                    continue;
                }
                totals[match m.kind { 24 => 0, 26 => 1, _ => 2 }] += 1;
                let &[(layer, anchor)] = layers.as_slice() else {
                    failures.push(label);
                    continue;
                };
                let (x, z) = scene.nav.cell_at(layer, &anchor).unwrap();
                let mut reachable = false;
                'search: for r in 0..=10 {
                    for u in x - r..=x + r {
                        for v in z - r..=z + r {
                            if (u - x).abs().max((v - z).abs()) != r { continue; }
                            let Some(at) = scene.walk_cell_center(layer, (u, v)) else { continue };
                            if scene.click_reachable(layer, at, target, anchor)
                                && scene.click_route(layer, at, target, anchor).is_some_and(|p| p.is_empty())
                            {
                                reachable = true;
                                break 'search;
                            }
                        }
                    }
                }
                if !reachable { failures.push(label); }
            }
            core.unload();
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(totals, [723, 48, 117]);
}
