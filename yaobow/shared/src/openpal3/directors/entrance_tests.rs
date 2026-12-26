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
