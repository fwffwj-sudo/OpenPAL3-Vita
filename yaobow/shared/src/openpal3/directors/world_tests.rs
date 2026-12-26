//! Real map selection, destination scripts and the SCE 125 unlocks.
use super::{entrance_tests::{STEPS, walk_into}, *};

fn key(route: &Route, key: Key) {
    route.input.borrow().tap(key);
    route.tick(1. / 30.);
    route.input.borrow().end_frame();
    route.tick(1. / 30.);
}

pub(super) fn choose_destination(route: &Route, id: u32) {
    assert!(route.director.sce_vm().world_map_open());
    route.tick(1. / 30.);
    let mask = route.director.sce_vm().global_state().persistent_state().world_destinations();
    assert_ne!(mask & (1u64 << id), 0);
    for _ in 0..(mask & ((1u64 << id) - 1)).count_ones() {
        key(route, Key::GamePadDPadRight);
    }
    key(route, Key::GamePadEast);
    assert!(!route.director.sce_vm().world_map_open());
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_world_map_exit_cancel_return_and_shushan_layers() {
    with_scene_assets(|assets, ui| {
        for story in [121200, 150900] {
            let slot = TestSlot::new();
            let (route, calls) = walk_into(
                assets, ui, &slot, "M21", "9", (193, 113), 2056, story,
            );
            for _ in 0..4 {
                route.tick(1. / 30.);
            }
            assert!(route.director.sce_vm().world_map_open());
            let at = route.director.controlled_role_position().unwrap();
            key(&route, Key::GamePadSouth);
            route.settle();
            assert!(!route.director.sce_vm().world_map_open());
            assert_eq!(calls.0.borrow().iter().filter(|&&p| p == 2056).count(), 1);
            assert_eq!(Vec3::sub(&at, &route.director.controlled_role_position().unwrap()).norm2(), 0.);
            key(&route, Key::GamePadR);
            assert!(!route.director.sce_vm().world_map_open(), "no shortcut in a maze");

            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let (dx, dz) = STEPS.into_iter().find(|&(dx, dz)| {
                let to = Vec3::new(at.x + dx as f32 * 12., at.y, at.z + dz as f32 * 12.);
                scene.test_nav_trigger(0, &scene.walk_player(0, at, to)).is_none()
            }).unwrap();
            route.step_toward(dx as f32, dz as f32, 12.);
            route.step_toward(-dx as f32, -dz as f32, 12.);
            for _ in 0..4 {
                route.tick(1. / 30.);
            }
            choose_destination(&route, 28);
            route.settle();
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert!(scene.name().eq_ignore_ascii_case("Q08"));
            assert!(scene.sub_name().eq_ignore_ascii_case(if story == 121200 { "q08p" } else { "q08" }));
            let p = route.director.controlled_role_position().unwrap();
            assert!(scene.get_distance_to_border_by_scene_coord(1, &p) > 0.);
            let vm = route.director.sce_vm();
            assert_eq!(vm.global_state().persistent_state().nav_layer(), 1);
            assert!(vm.state().context().sce_name().eq_ignore_ascii_case("Q08"));
            assert_eq!(calls.0.borrow().iter().filter(|&&p| p == 128).count(), 1);
            drop(vm);
            key(&route, Key::GamePadR);
            choose_destination(&route, 11);
            route.settle();
            assert!(route.manager.scn_scene().unwrap().inner::<ScnScene>()
                .name().eq_ignore_ascii_case("Q12"));
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_world_map_anxi_to_undersea_starts_arrival_once() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let (route, calls) = walk_into(
            assets, ui, &slot, "Q16", "q16", (389, 82), 139, 140200,
        );
        for _ in 0..4 {
            route.tick(1. / 30.);
        }
        choose_destination(&route, 14);
        let mut idle = 0;
        for tick in 0..4000 {
            if tick % 4 == 1 && !route.director.is_loading() {
                route.input.borrow().tap(Key::GamePadEast);
            }
            route.tick(1. / 30.);
            route.input.borrow().end_frame();
            idle = if route.director.sce_vm().is_busy() { 0 } else { idle + 1 };
            if idle == 8 || calls.0.borrow().len() > 32 {
                break;
            }
        }
        let vm = route.director.sce_vm();
        let state = vm.global_state().persistent_state();
        assert!(state.scene_name().unwrap().eq_ignore_ascii_case("M23"));
        assert_eq!(state.get_global(i16::MIN), Some(140300));
        assert_eq!(calls.0.borrow().iter().filter(|&&p| p == 1001).count(), 1);
        assert!(!vm.is_busy());
    });
}

fn town_save(assets: &Rc<AssetManager>, app: &str, stage: i32) -> PersistentState {
    let mut seed = PersistentState::new(app.into());
    seed.stats_mut().fill_all_resources(&assets.stats_data());
    seed.set_scene_name("Q11".into(), "q11".into());
    seed.set_global(i16::MIN, stage);
    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    manager.push_scene(assets.load_scn("Q11", "q11"));
    let comp = manager.scn_scene().unwrap();
    let scene = comp.inner::<ScnScene>();
    seed.set_position(scene.player_script_position(0, 145., 389.));
    seed
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_world_map_unlocks_from_q11_and_clicks_a_city_after_reload() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = town_save(assets, slot.app(), 110900);
        // Explicit empty state: only actual SCE 125 writes can grant flight.
        seed.set_world_destination(0, 0);
        seed.try_save(1).unwrap();
        let calls = Entrances::default();
        let load = || Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        let route = load();
        key(&route, Key::GamePadR);
        assert!(!route.director.sce_vm().world_map_open());
        route.director.sce_vm_mut().call_proc(1001);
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
        assert!(!route.director.sce_vm().is_busy());
        let mask = {
            let vm = route.director.sce_vm();
            let state = vm.global_state().persistent_state();
            assert_eq!(state.get_global(i16::MIN), Some(111000));
            assert_eq!(state.world_destinations().count_ones(), 22);
            state.try_save(1).unwrap();
            state.world_destinations()
        };
        drop(route);
        let route = load();
        let [w, h] = ui.imgui_context().context_mut().io().display_size;
        assert_eq!(route.director.sce_vm().global_state().persistent_state().world_destinations(), mask);
        super::pointer_tests::click(&route, [0.07 * h, 0.93 * h]);
        route.tick(1. / 30.);
        assert!(route.director.sce_vm().world_map_open());
        // First row, first column. 22 destinations in three columns.
        let s = (w / 960.).min(h / 544.);
        super::pointer_tests::click(&route, [w * 0.5 - 142. * s, h * 0.5 - 153.5 * s]);
        route.settle();
        let comp = route.manager.scn_scene().unwrap();
        assert!(comp.inner::<ScnScene>().name().eq_ignore_ascii_case("Q07"));
        assert_eq!(calls.0.borrow().iter().filter(|&&p| p == 100).count(), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_world_map_all_unlocked_routes_load_walkable_landings() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        // Legacy slot after the last unlock. Stop after the area module
        // replaces the travel script; later plot events have their own tests.
        let seed = town_save(assets, slot.app(), 150900);
        let mut total = 0;
        for id in 0..38 {
            if seed.world_destinations() & (1u64 << id) == 0 {
                continue;
            }
            seed.try_save(1).unwrap();
            let calls = Entrances::default();
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
            );
            key(&route, Key::GamePadR);
            choose_destination(&route, id);
            let mut staged = route.director.is_loading();
            for _ in 0..1200 {
                route.tick(1. / 30.);
                if route.director.is_loading() {
                    staged = true;
                } else if staged {
                    break;
                }
            }
            assert!(staged && !route.director.is_loading(), "route {id}");
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let p = route.director.controlled_role_position().unwrap();
            let vm = route.director.sce_vm();
            let state = vm.global_state().persistent_state();
            let layer = state.nav_layer();
            assert!(calls.0.borrow().contains(&(100 + id)));
            assert!(scene.name().eq_ignore_ascii_case(vm.state().context().sce_name()));
            assert!(scene.get_distance_to_border_by_scene_coord(layer, &p) > 0.);
            let cell = scene.nav().cell_at(layer, &p).unwrap();
            assert!(STEPS.into_iter().any(|(x, z)| {
                let to = Vec3::new(p.x + 12. * x as f32, p.y, p.z + 12. * z as f32);
                scene.nav().cell_at(layer, &scene.walk_player(layer, p, to)) != Some(cell)
            }), "route {id} has no exit");
            total += 1;
        }
        assert_eq!(total, 29);
    });
}
