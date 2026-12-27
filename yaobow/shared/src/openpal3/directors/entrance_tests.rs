//! Field input across a pair of doors must not send the player straight back.
use super::*;

pub(super) const STEPS: [(i32, i32); 4] = [(0, 1), (0, -1), (1, 0), (-1, 0)];

fn approach(scene: &ScnScene, proc_id: u32, edge: (i32, i32)) -> (Vec3, i32, i32) {
    approach_on_layer(scene, 0, proc_id, edge)
}

pub(super) fn approach_on_layer(
    scene: &ScnScene, layer: usize, proc_id: u32, edge: (i32, i32),
) -> (Vec3, i32, i32) {
    let (x, z) = edge;
    for r in 0..=8 {
        for u in x - r..=x + r {
            for v in z - r..=z + r {
                if scene.nav().get(layer, u, v).is_none_or(|c| c.distance_to_border == 0) {
                    continue;
                }
                let at = layer_cell(scene, layer, u, v);
                if scene.test_nav_trigger(layer, &at).is_some() {
                    continue;
                }
                for (dx, dz) in STEPS {
                    let to = Vec3::new(at.x + 12. * dx as f32, at.y, at.z + 12. * dz as f32);
                    let next = scene.walk_player(layer, at, to);
                    if scene.test_nav_trigger(layer, &next) == Some(proc_id) {
                        return (at, dx, dz);
                    }
                }
            }
        }
    }
    panic!("no footpath into {proc_id}");
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_doors_wait_until_the_player_walks_back() {
    with_scene_assets(|assets, ui| {
        for (map, room, edge, enter, dest, layer, back) in [
            ("M02", "3", (14, 33), 102, "1", 0, 101),
            ("M02", "2", (55, 107), 108, "3", 0, 107),
            ("Q01", "yn15", (85, 4), 141, "ya", 1, 142),
            ("Q11", "n05a", (14, 24), 110, "n04", 1, 109),
            ("Q08", "qn09a", (11, 24), 118, "q08p", 1, 117),
        ] {
            eprintln!("{map}/{room} walk into {enter} -> {dest}");
            let slot = TestSlot::new();
            let (route, calls) = walk_into(assets, ui, &slot, map, room, edge, enter, 0);
            route.settle();
            for _ in 0..8 {
                route.tick(1. / 30.);
            }
            let trace = calls.0.borrow().clone();
            assert_eq!(trace.iter().filter(|&&pid| pid == enter).count(), 1, "{trace:?}");
            assert!(!trace.contains(&back), "immediate return via {back}: {trace:?}");
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert!(scene.sub_name().eq_ignore_ascii_case(dest));
            assert_eq!(route.director.sce_vm().global_state().persistent_state().nav_layer(), layer);
            let p = route.director.controlled_role_position().unwrap();
            assert!(scene.get_distance_to_border_by_scene_coord(layer, &p) > 0.);
            assert_eq!(scene.test_nav_trigger(layer, &p), Some(back));
            // Loading while still inside the exit must not fire it either.
            route.director.sce_vm().global_state().persistent_state().try_save(1).unwrap();
            drop(comp);
            drop(route);
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
            );
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert!(scene.sub_name().eq_ignore_ascii_case(dest));
            assert!(!calls.0.borrow().contains(&back));
            let mut path = Vec::new();
            'exit: for (dx, dz) in STEPS {
                let mut at = p;
                path.clear();
                for _ in 0..8 {
                    let to = Vec3::new(at.x + 12. * dx as f32, at.y, at.z + 12. * dz as f32);
                    let q = scene.walk_player(layer, at, to);
                    if (q.x - to.x).hypot(q.z - to.z) > 0.1 || scene.test_nav_layer_trigger(layer, &q) {
                        break;
                    }
                    path.push((dx as f32, dz as f32));
                    match scene.test_nav_trigger(layer, &q) {
                        None => break 'exit,
                        Some(pid) if pid == back => at = q,
                        _ => break,
                    }
                }
                path.clear();
            }
            assert!(!path.is_empty(), "no clear path out from {p:?}");
            for &(dx, dz) in &path {
                route.step_toward(dx, dz, 12.);
                assert!(!calls.0.borrow().contains(&back));
            }
            let outside = route.director.controlled_role_position().unwrap();
            assert_eq!(scene.test_nav_trigger(layer, &outside), None);
            let (dx, dz) = *path.last().unwrap();
            route.step_toward(-dx, -dz, 12.);
            assert_eq!(calls.0.borrow().iter().filter(|&&p| p == back).count(), 1);
        }
    });
}

pub(super) fn walk_into(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    slot: &TestSlot,
    map: &str,
    room: &str,
    edge: (i32, i32),
    enter: u32,
    story: i32,
) -> (Route, Entrances) {
    let mut seed = PersistentState::new(slot.app().into());
    seed.stats_mut().fill_all_resources(&assets.stats_data());
    seed.set_scene_name(map.into(), room.into());
    seed.set_global(i16::MIN, story);
    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    manager.push_scene(assets.load_scn(map, room));
    let (at, dx, dz) = approach(manager.scn_scene().unwrap().inner::<ScnScene>(), enter, edge);
    manager.pop_scene();
    seed.set_position(at);
    seed.try_save(1).unwrap();
    let calls = Entrances::default();
    let route = Route::load_with_audio(
        slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
    );
    assert!(!calls.0.borrow().contains(&enter));
    route.step_toward(dx as f32, dz as f32, 12.);
    (route, calls)
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_q01_pawnshop_outer_doors_use_the_matching_hall_exit() {
    with_scene_assets(|assets, ui| {
        for (room, edge, missing) in [
            ("1", (30, 143), 389),
            ("2", (32, 89), 363),
            ("3", (32, 89), 347),
            ("4", (32, 84), 331),
        ] {
            eprintln!("Q01/{room} -> {missing}");
            let slot = TestSlot::new();
            let (route, calls) = walk_into(assets, ui, &slot, "Q01", room, edge, missing, 140100);
            route.settle();
            assert!(calls.0.borrow().contains(&(missing + 1)));
            assert!(!calls.0.borrow().contains(&missing));
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert!(scene.sub_name().eq_ignore_ascii_case("d"));
            let p = route.director.controlled_role_position().unwrap();
            assert!(scene.get_distance_to_border_by_scene_coord(0, &p) > 0.);
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m22_slope_continues_to_the_party_reunion() {
    with_scene_assets(|assets, ui| {
        for (room, edge, enter, story) in [
            ("1", (52, 26), 1001, 130200),
            ("1", (52, 26), 1001, 130400),
            ("2", (5, 13), 102, 130400),
            ("2", (5, 13), 102, 130500),
        ] {
            let slot = TestSlot::new();
            let (route, calls) = walk_into(assets, ui, &slot, "M22", room, edge, enter, story);
            for tick in 0..5000 {
                if tick % 4 == 1 && !route.director.is_loading() {
                    route.input.borrow().tap(Key::GamePadEast);
                }
                route.tick(1. / 30.);
                route.input.borrow().end_frame();
                if !route.director.sce_vm().is_busy() {
                    break;
                }
            }
            let vm = route.director.sce_vm();
            let state = vm.global_state().persistent_state();
            eprintln!("M22 {story}: {:?}, {:?}, {:?}, {:?}", calls.0.borrow(),
                vm.script_progress(), state.sub_scene_name(), state.get_global(i16::MIN));
            assert_eq!(state.get_global(i16::MIN), Some(130600));
            for id in [1003, 1004, 1005] {
                let expected = usize::from(id != 1003 || story != 130500);
                assert_eq!(calls.0.borrow().iter().filter(|&&p| p == id).count(), expected);
            }
            assert!(!vm.is_busy());
            assert!(vm.global_state().adv_input_enabled());
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert_eq!(scene.sub_name(), "3");
            let p = route.director.controlled_role_position().unwrap();
            assert!(scene.get_distance_to_border_by_scene_coord(0, &p) > 0.);
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_rare_exits_zhenjiang_guild_hall_stairs() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let (route, calls) = walk_into(assets, ui, &slot, "Q03", "n03", (2, 27), 443, 0);
        route.settle();
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert!(scene.sub_name().eq_ignore_ascii_case("n05"));
        assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 443).count(), 1);
        assert!(!calls.0.borrow().contains(&444));
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_penglai_portal_crossings_and_return_markers() {
    with_scene_assets(|assets, ui| {
        // The upper pad also warps within M06/2. The three lower pads
        // deliberately share a callback but have separate entry cells.
        for (room, edge, pid, dest) in [
            ("2", (26, 142), 114, (21., 40.)),
            ("3", (203, 94), 118, (183., 198.)),
            ("3", (233, 194), 118, (183., 198.)),
            ("3", (13, 5), 118, (183., 198.)),
        ] {
            let slot = TestSlot::new();
            let (r, calls) = walk_into(assets, ui, &slot, "M06", room, edge, pid, 21300);
            r.settle();
            let comp = r.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert!(r.director.props.borrow().portal_view_offset.is_none());
            let at = r.director.controlled_role_position().unwrap();
            let to = scene.player_script_position(0, dest.0, dest.1);
            assert_eq!(scene.sub_name(), "2");
            assert_eq!(calls.0.borrow().iter().filter(|&&n| n == pid).count(), 1);
            assert!((at.x - to.x).abs() < 1. && (at.z - to.z).abs() < 1., "{at:?} != {to:?}");
            assert!(r.director.sce_vm().global_state().adv_input_enabled());
            let world = r.manager.scene().unwrap();
            let marker = world.find_named("PAL3_PORTAL_8", false).unwrap();
            assert!(marker.visible());
            assert_eq!(scene.test_nav_trigger(0, &marker.world_transform().position()), Some(114));
            assert!(world.find_named("PAL3_PORTAL_6", false).is_none());
            assert!(world.find_named("PAL3_PORTAL_7", false).is_none());
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_rare_exits_penglai_trap_floor_transfers() {
    with_scene_assets(|assets, ui| {
        for (proc_id, edge) in [(113, (12, 63)), (115, (207, 34)), (116, (200, 54))] {
            let slot = TestSlot::new();
            let (route, calls) = walk_into(assets, ui, &slot, "M06", "2", edge, proc_id, 0);
            route.settle();
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert!(scene.sub_name().eq_ignore_ascii_case("3"));
            assert_eq!(calls.0.borrow().iter().filter(|&&n| n == proc_id).count(), 1);
            if proc_id == 116 {
                let world = route.manager.scene().unwrap();
                let player = route.director.controlled_role_position().unwrap();
                let eye = || Vec3::sub(&world.camera().transform().position(), &player);
                // Face pad 6 from the open side of the room. Allow manual
                // rotation, and do not snap back after the stick is released.
                let start = eye();
                assert!(start.x.abs() < 1. && start.z < -550., "{start:?}");
                route.input.borrow().set_axis(Axis::RightStickX, 1.);
                for _ in 0..5 {
                    route.tick(1. / 30.);
                }
                route.input.borrow().clear_axis(Axis::RightStickX);
                route.tick(1. / 30.);
                let turned = eye();
                assert!(turned.x.abs() > 80.);
                route.tick(1. / 30.);
                assert!(Vec3::sub(&turned, &eye()).norm() < 1.);
            }
            assert!(scene.get_distance_to_border_by_scene_coord(0,
                &route.director.controlled_role_position().unwrap()) > 0.);
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_rare_exits_ice_runout_hides_the_blocking_snowball() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let mut seed = PersistentState::new(slot.app().into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.set_scene_name("M22".into(), "3".into());
        seed.set_global(i16::MIN, 130600);
        seed.set_nav_layer(1);
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        manager.push_scene(assets.load_scn("M22", "3"));
        let comp = manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let base = scene.nav_min_coord(1);
        let height = scene.nav().get(1, 167, 141).unwrap().height;
        seed.set_position(Vec3::new(base.x + 167.5 * 12., height, base.z + 141.5 * 12.));
        seed.try_save(1).unwrap();
        manager.pop_scene();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let ball = scene.get_root_object(25).unwrap();
        assert!(ball.visible());
        route.step_toward(1., 0., 12.);
        route.settle();
        assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 502).count(), 1);
        assert!(!ball.visible());
        assert!(!route.director.sce_vm().is_busy());
    });
}

// Use the 12-unit movement grid. Re-plan after each event because
// falling bridges and consumed triggers change the legal route.
#[derive(Clone, Copy, Debug)]
pub(super) enum WalkTarget {
    Event(u32),
    Strip(i32, i32),
    Cell(i32, i32),
}

use WalkTarget::*;

pub(super) fn walk_to(route: &Route, layer: usize, target: WalkTarget) -> (Vec3, f32, f32) {
    use std::collections::{HashMap, VecDeque};
    let comp = route.manager.scn_scene().unwrap();
    let scene = comp.inner::<ScnScene>();
    let current = || route.director.sce_vm().global_state().persistent_state().nav_layer();
    let position = || route.director.controlled_role_position().unwrap();
    assert!(!route.director.sce_vm().global_state().pass_through_wall());
    assert_eq!(current(), layer);
    let start = scene.nav().cell_at(layer, &position()).unwrap();
    if matches!(target, Cell(x, z) if (x, z) == start) {
        return (position(), 0., 0.);
    }
    let leaving = scene.test_nav_trigger(layer, &position());
    // The director latches paired stairs until the player has left the
    // landing. In Q02 the only way off the landing crosses a second
    // cell of that same strip. Do not re-enter it from ordinary ground.
    let on_landing = route.director.props.borrow().layer_switch_triggered
        && scene.test_nav_layer_trigger(layer, &position());
    let mut via = HashMap::from([(start, start)]);
    let mut queue = VecDeque::from([start]);
    let goal = 'find: loop {
        let Some((x, z)) = queue.pop_front() else {
            panic!("no route from {start:?} on L{layer} to {target:?}");
        };
        let y = scene.nav().get(layer, x, z).unwrap().height;
        for (dx, dz) in STEPS {
            let next = (x + dx, z + dz);
            if via.contains_key(&next) { continue; }
            let Some(tile) = scene.nav().get(layer, next.0, next.1) else { continue };
            if tile.distance_to_border == 0 || (tile.height - y).abs() > 45. { continue; }
            let center = layer_cell(scene, layer, next.0, next.1);
            let event = scene.test_nav_trigger(layer, &center);
            let seam = scene.test_nav_layer_trigger(layer, &center);
            via.insert(next, (x, z));
            let found = match target {
                Event(id) => event == Some(id),
                Strip(u, v) => seam && next == (u, v),
                Cell(u, v) => !seam && next == (u, v),
            };
            if found { break 'find next; }
            let leaving_strip = on_landing && seam
                && scene.test_nav_layer_trigger(layer, &layer_cell(scene, layer, x, z));
            if (!seam || leaving_strip) && (event.is_none() || event == leaving) {
                queue.push_back(next);
            }
        }
    };
    let mut path = vec![goal];
    while *path.last().unwrap() != start {
        path.push(via[path.last().unwrap()]);
    }
    eprintln!("{} L{layer} {start:?} -> {goal:?} ({target:?}), {} cells", scene.sub_name(), path.len() - 1);
    let mut last = (position(), 0., 0.);
    for &(x, z) in path.iter().rev().skip(1) {
        let d = Vec3::sub(&layer_cell(scene, layer, x, z), &position());
        last = (position(), d.x, d.z);
        route.step_toward(d.x, d.z, d.x.hypot(d.z));
        if (x, z) != goal {
            assert_eq!(current(), layer, "early layer change at {x} {z}");
            assert_eq!(scene.nav().cell_at(layer, &position()), Some((x, z)), "to {goal:?}");
        }
    }
    match target {
        Strip(..) => assert_ne!(current(), layer, "strip {goal:?}"),
        Cell(..) => assert_eq!(scene.nav().cell_at(layer, &position()), Some(goal)),
        Event(_) => {}
    }
    last
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_ice_party_snowball_routes_and_boss() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let (route, calls) = walk_into(assets, ui, &slot, "M22", "1", (52, 26), 1001, 130200);
        // No repositioning between the ski slope and the world map.
        // Desktop director tests omit roaming encounters.
        let play = |pid, story, room: &str| {
            for tick in 0..6000 {
                if tick % 4 == 1 && !route.director.is_loading() {
                    route.input.borrow().tap(Key::GamePadEast);
                }
                route.tick(1. / 30.);
                route.input.borrow().end_frame();
                let vm = route.director.sce_vm();
                if vm.global_state().story_battle().current().is_some()
                    || (!vm.is_busy() && !route.manager.scn_scene().unwrap()
                        .inner::<ScnScene>().mechanism_input_locked())
                {
                    break;
                }
            }
            let vm = route.director.sce_vm();
            let state = vm.global_state().persistent_state();
            assert_eq!(state.get_global(i16::MIN), Some(story), "{pid} {:?}", vm.script_progress());
            assert_eq!(state.sub_scene_name().as_deref(), Some(room));
            assert_eq!(calls.0.borrow().iter().filter(|&&n| n == pid).count(), 1, "{pid}");
            if pid == 1008 {
                let req = vm.global_state().story_battle().current().unwrap();
                assert_eq!(req.enemies.map(|id| id.unwrap_or_default()), [0, 0, 0, 0, 0, 721]);
                assert!(req.encounter_role.is_none());
            } else {
                assert!(vm.global_state().adv_input_enabled() && !vm.is_busy(), "{pid}");
                assert!(!route.manager.scn_scene().unwrap().inner::<ScnScene>().mechanism_input_locked(), "{pid}");
            }
        };
        play(1001, 130600, "3");
        walk_to(&route, 0, Event(1006));
        play(1006, 130700, "3");
        walk_to(&route, 0, Event(1007));
        play(1007, 130900, "3");
        walk_to(&route, 0, Strip(255, 98));
        walk_to(&route, 1, Event(502));
        play(502, 130900, "3");
        walk_to(&route, 1, Strip(143, 4));
        walk_to(&route, 0, Event(103));
        play(103, 130900, "4");
        for pid in [500, 501] {
            let (at, dx, dz) = walk_to(&route, 0, Event(pid));
            play(pid, 130900, "4");
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let landing = route.director.controlled_role_position().unwrap();
            assert!(scene.test_nav_trigger(0, &landing).is_none());
            let mut save = PersistentState::new(slot.app().into());
            scene.snapshot_mechanisms(&mut save);
            // Reactivate before restoring, so this proves a real reload of
            // the spent trigger even when using the same scene instance.
            scene.set_mechanism_active(if pid == 500 { 27 } else { 22 }, true);
            assert_eq!(scene.test_nav_trigger(0, &landing), Some(pid));
            scene.restore_mechanisms(&save);
            assert!(scene.test_nav_trigger(0, &landing).is_none());
            route.step_toward(-dx, -dz, 12.);
            let back = route.director.controlled_role_position().unwrap();
            assert_eq!(scene.nav().cell_at(0, &back), scene.nav().cell_at(0, &at));
            route.step_toward(dx, dz, 12.);
            route.tick(1. / 30.);
            let pos = route.director.controlled_role_position().unwrap();
            assert_eq!(scene.nav().cell_at(0, &pos), scene.nav().cell_at(0, &landing));
            assert_eq!(calls.0.borrow().iter().filter(|&&n| n == pid).count(), 1);
            assert!(!scene.mechanism_input_locked() && !route.director.sce_vm().is_busy());
            if pid == 500 {
                // The first avalanche closes the direct road. Use the
                // bridges to reach the high path and descend behind it.
                walk_to(&route, 0, Strip(81, 138));
                let top = route.director.controlled_role_position().unwrap();
                assert!(scene.test_nav_layer_trigger(1, &top));
                walk_to(&route, 1, Strip(138, 5));
            }
        }
        {
            let mut vm = route.director.sce_vm_mut();
            let mut state = vm.global_state_mut().persistent_state_mut();
            prepare_story_party(&mut state, assets, 75);
        }
        walk_to(&route, 0, Event(105));
        play(105, 130900, "5");
        if !calls.0.borrow().contains(&1008) {
            walk_to(&route, 0, Event(1008));
        }
        play(1008, 130900, "5");
        route.play_story_battles(131000, &[[0, 0, 0, 0, 0, 721]]);
        walk_to(&route, 0, Event(1009));
        route.play_story_battles(131001, &[
            [0, 0, 0, 0, 0, 726], [0, 0, 0, 0, 0, 727],
        ]);
        assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 1009).count(), 1);
        walk_to(&route, 0, Event(107));
        for _ in 0..4 { route.tick(1. / 30.); }
        assert!(route.director.sce_vm().world_map_open());
        assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 107).count(), 1);
    });
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_ice_party_once_flags_do_not_consume_conditional_story_zones() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    for (map, block, pid, edge) in [
        ("M17", "10", 1001, (47, 27)),
        ("Q16", "q16", 1302, (33, 131)),
    ] {
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        manager.push_scene(assets.load_scn(map, block));
        let comp = manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let (at, dx, dz) = approach(scene, pid, edge);
        let to = scene.walk_player(0, at, Vec3::new(at.x + dx as f32 * 12., at.y, at.z + dz as f32 * 12.));
        assert_eq!(scene.walk_trigger(0, &at, &to), Some(pid));
        assert_eq!(scene.walk_trigger(0, &to, &to), None);
        assert_eq!(scene.walk_trigger(0, &to, &at), None);
        assert_eq!(scene.walk_trigger(0, &at, &to), Some(pid));
        manager.pop_scene();
    }
}
