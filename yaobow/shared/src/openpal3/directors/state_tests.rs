//! Capture the immediate result of a transition before another tick can mask a stale save.
use super::*;
use crate::scripting::sce::{SceCommand, commands::SceCommandRoleSetLayer};

struct NoHooks;
impl SceProcHooks for NoHooks {
    fn proc_begin(&self, _: &str, _: u32, _: &mut GlobalState) {}
    fn proc_end(&self, _: &str, _: u32, _: &mut GlobalState) {}
}

#[track_caller]
fn check_layer(route: &Route, app: &str, expected: usize) {
    let vm = route.director.sce_vm();
    let entity = route.manager.get_resolved_role(vm.state(), -1).unwrap();
    let controller = RoleController::get_role_controller(entity.clone()).unwrap();
    let position = entity.transform().borrow().position();
    let layer = controller.inner::<RoleController>().nav_layer();
    assert_eq!(layer, expected, "live layer");
    vm.global_state().persistent_state().try_save(1).unwrap();
    let saved = PersistentState::try_load(app, 1).unwrap();
    assert_eq!(saved.nav_layer(), layer, "save lagged the live layer");
    let p = saved.position();
    assert_eq!([p.x, p.y, p.z], [position.x, position.y, position.z]);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_skip_field_battles_blocks_contact_only_until_reenabled() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "1".into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        let mut legacy = serde_json::to_value(&seed).unwrap();
        legacy.as_object_mut().unwrap().remove("skip_field_battles");
        let seed: PersistentState = serde_json::from_value(legacy).unwrap();
        assert!(!seed.skip_field_battles);
        seed.try_save(1).unwrap();
        let load = || {
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), NoHooks,
            );
            route.director.props.borrow_mut().simulate_beta_encounters = true;
            route
        };
        let contact = |route: &Route| {
            let component = route.manager.scn_scene().unwrap();
            let enemy = component.inner::<ScnScene>().get_role_entity(11).unwrap();
            assert!(enemy.visible());
            let mut spot = enemy.transform().borrow().position();
            spot.x += 1.;
            assert!(route.director.teleport_controlled_role(spot));
            route.tick(1. / 30.);
        };
        let route = load();
        let menu = route.director.sce_vm().global_state().menu_state();
        assert!(!menu.skip_field_battles());
        menu.set_skip_field_battles(true);
        for _ in 0..8 {
            contact(&route);
            assert!(route.director.sce_vm().global_state().story_battle().current().is_none());
        }
        assert_eq!(route.director.props.borrow().encounter_rng.draws(), 0);
        route.director.sce_vm().global_state().persistent_state().try_save(1).unwrap();
        let route = load();
        let menu = route.director.sce_vm().global_state().menu_state();
        assert!(menu.skip_field_battles());
        contact(&route);
        assert!(route.director.sce_vm().global_state().story_battle().current().is_none());
        menu.set_skip_field_battles(false);
        contact(&route);
        let vm = route.director.sce_vm();
        let req = vm.global_state().story_battle().current().expect("M01 contact");
        assert_eq!(req.encounter_role, Some(11));
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_bishan_compass_allows_exploration_and_consumes_touch_release() {
    use radiance::imgui::MouseInput;
    with_scene_assets(|assets, ui| {
        crate::openpal3::ui_art::fixture::install(assets);
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "1".into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.try_save(1).unwrap();
        let route =
            Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let scene = route.manager.scene().unwrap();
        let field = route.manager.scn_scene().unwrap();
        // This synthetic slot starts at world zero, outside Bishan's walkable path.
        let start = field_cell(field.inner::<ScnScene>(), 82, 220);
        assert!(route.director.teleport_controlled_role(start));
        let context = ui.imgui_context();
        let click = || {
            let ctx = context.context_mut();
            let io = ctx.io();
            let [w, h] = io.display_size;
            let [sx, sy] = io.display_framebuffer_scale;
            let scale = (w / 800.).min(h / 600.);
            context
                .mouse_input()
                .borrow_mut()
                .enqueue(MouseInput::Click {
                    button: imgui::MouseButton::Left,
                    position: Some([46. * scale * sx, (h - 56. * scale) * sy]),
                })
                .unwrap();
        };
        let tick = || route.tick(1. / 30.);
        assert!(scene.is_active());
        click();
        tick();
        assert!(!scene.is_active());
        tick();
        tick();
        assert!(scene.is_active());
        assert!(route.director.props_mut().map.open);
        click();
        tick();
        tick();
        tick();
        assert!(scene.is_active());
        assert!(!route.director.props_mut().map.open);

        for close in [Key::GamePadSouth, Key::GamePadL] {
            route.input.borrow().tap(Key::GamePadL);
            tick();
            route.input.borrow().end_frame();
            assert!(scene.is_active());
            assert!(route.director.props_mut().map.open);
            let before = route.director.controlled_role_position().unwrap();
            for (dx,dz) in [(1.,0.),(0.,1.),(-1.,0.),(0.,-1.)] {
                route.step_toward(dx,dz,6.);
                if Vec3::sub(&route.director.controlled_role_position().unwrap(), &before).norm() > 1. {
                    break;
                }
            }
            assert!(Vec3::sub(&route.director.controlled_role_position().unwrap(), &before).norm() > 1.);
            assert!(route.director.props_mut().map.open);
            route.input.borrow().tap(close);
            tick();
            route.input.borrow().end_frame();
            assert!(!route.director.props_mut().map.open);
            tick();
            assert!(scene.is_active());
        }

        // Exercise each gate without ticking the VM: it would clear the
        // synthetic dialog or start a full battle before we can check capture.
        let assert_blocked = || {
            route.input.borrow().tap(Key::GamePadL);
            click();
            for _ in 0..2 {
                ui.update(1. / 30., |_| {
                    assert!(!route.director.props_mut().map_input());
                });
                route.input.borrow().end_frame();
            }
        };
        let hud = route.director.sce_vm().state().status_renderer();
        hud.set_menu_open(true);
        assert_blocked();
        hud.set_menu_open(false);
        crate::scripting::sce::commands::SceCommandDlg::new("test".into())
            .initialize(
                route.manager.clone(),
                route.director.props_mut().sce_vm.state_mut(),
            );
        assert_blocked();
        {
            let mut props = route.director.props_mut();
            let state = props.sce_vm.global_state_mut();
            state.set_adv_input_enabled(true);
            let battle = state.story_battle_mut();
            let id = battle.request([301, 0, 0, 0, 0, 0], true).unwrap();
            battle.begin(id).unwrap();
        }
        assert_blocked();
        assert!(scene.is_active());
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_bishan_victory_publishes_the_encounter_with_the_reward() {
    check_bishan_return(false);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_bishan_escape_publishes_the_encounter_without_a_kill_reward() {
    check_bishan_return(true);
}

fn check_bishan_return(escape: bool) {
    let slot = TestSlot::new();
    let path = slot.0.join("Save/1.json");
    // Let the battle release its ImGui context before rebuilding the field.
    let expected = crate::openpal3::combat::trial::save_bishan_encounter_return(escape, &path);
    let check = |saved: &PersistentState| {
        assert_eq!(saved.battle_fields(), expected.battle_fields());
        assert_eq!(
            saved.scene_encounters("M01", "1"),
            expected.scene_encounters("M01", "1")
        );
        assert!(
            saved
                .encountered_enemies()
                .eq(expected.encountered_enemies())
        );
    };
    with_scene_assets(|assets, ui| {
        for _ in 0..2 {
            check(&PersistentState::try_load(slot.app(), 1).unwrap());
            let route = Route::load_with_audio(
                slot.app(),
                assets,
                ui,
                "wg005",
                Default::default(),
                NoHooks,
            );
            let component = route.manager.scn_scene().unwrap();
            let scene = component.inner::<ScnScene>();
            for (id, enabled) in [(11, false), (13, true)] {
                let entity = scene.get_role_entity(id).unwrap();
                assert_eq!(entity.visible(), enabled);
                let controller = RoleController::get_role_controller(entity).unwrap();
                assert_eq!(controller.inner::<RoleController>().is_active(), enabled);
            }
            let state = route.director.sce_vm();
            let saved = state.global_state().persistent_state();
            check(&saved);
            saved.try_save(1).unwrap();
        }
    });
    check(&PersistentState::try_load(slot.app(), 1).unwrap());
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_layer_transition_is_saved_before_the_next_tick() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.try_save(1).unwrap();
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let route = load();
        check_layer(&route, slot.app(), 0);
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        // Walk into the strip at z=95. The first valid cell on the other
        // layer lies beyond the strip, so both the position and layer change.
        let from = field_cell(scene, 39, 96);
        let to = field_cell(scene, 39, 95);
        assert!(scene.test_nav_layer_trigger(0, &to));
        assert!(route.director.teleport_controlled_role(from));
        let m = route
            .manager
            .scene()
            .unwrap()
            .camera()
            .transform()
            .matrix()
            .clone();
        route.input.borrow().set_axis(Axis::LeftStickX, m[0][2]);
        route.input.borrow().set_axis(Axis::LeftStickY, m[0][0]);
        route.tick((from.z - to.z) / 175.);
        route.input.borrow().clear_axis(Axis::LeftStickX);
        route.input.borrow().clear_axis(Axis::LeftStickY);
        let landing = route.director.controlled_role_position().unwrap();
        assert!(landing.z < to.z);
        assert!(scene.get_distance_to_border_by_scene_coord(1, &landing) > 0.);
        check_layer(&route, slot.app(), 1);
        let before = heading(&route);
        drop(component);
        drop(route);
        let route = load();
        check_layer(&route, slot.app(), 1);
        check_heading(&route, before);
        let restored = route.director.controlled_role_position().unwrap();
        assert_eq!(
            [restored.x, restored.y, restored.z],
            [landing.x, landing.y, landing.z]
        );
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_progress_layer_inputs_and_immediate_reload() {
    with_scene_assets(|assets, ui| {
        // M11's diagonal seam in both directions, three overpasses and
        // an overlapping pair of strips that used to switch while idle.
        for (map, block, layer, x, z, dx, dz) in [
            ("m11", "1", 0, 158, 352, 1, 0),
            ("m11", "1", 1, 204, 370, -1, 0),
            ("M03", "1", 1, 3, 4, 1, -1),
            ("M20", "1", 1, 3, 5, 1, -1),
            ("M22", "6", 1, 473, 9, 1, 0),
            ("M22", "3", 1, 255, 89, -1, 0),
            ("M22", "4", 0, 82, 138, -1, 0),
            ("M22", "4", 1, 42, 67, 1, 0),
            ("Q02", "Q02", 1, 37, 130, 0, 1),
        ] {
            eprintln!("cross {map}/{block} layer {layer} from {x},{z}");
            let slot = TestSlot::new();
            let mut seed = PersistentState::new(slot.app().into());
            seed.set_scene_name(map.into(), block.into());
            seed.stats_mut().fill_all_resources(&assets.stats_data());
            seed.set_nav_layer(layer);
            let start = {
                let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
                manager.push_scene(assets.load_scn(map, block));
                let component = manager.scn_scene().unwrap();
                let scene = component.inner::<ScnScene>();
                let origin = scene.nav_min_coord(layer);
                let y = scene.nav().get(layer, x, z).unwrap().height;
                Vec3::new(origin.x + (x as f32 + 0.5) * 12., y, origin.z + (z as f32 + 0.5) * 12.)
            };
            seed.set_position(start);
            seed.try_save(1).unwrap();
            let load = || Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), NoHooks,
            );
            let route = load();
            if map == "M22" && block == "3" {
                // The diagonal tip used to strand the party at (257,95)
                // on L0. Stay on L1, walk back and retry a little further
                // down the ramp. The normal crossing must remain usable.
                route.step_toward(-1., -1., 12. * std::f32::consts::SQRT_2);
                check_layer(&route, slot.app(), layer);
                let cell = || {
                    let comp = route.manager.scn_scene().unwrap();
                    let pos = route.director.controlled_role_position().unwrap();
                    comp.inner::<ScnScene>().nav().cell_at(layer, &pos).unwrap()
                };
                assert_eq!(cell(), (254, 88));
                route.step_toward(1., 0., 12.);
                route.step_toward(0., 1., 12.);
                route.step_toward(0., 1., 12.);
                assert_eq!(cell(), (255, 90));
            }
            let (dx, dz) = (dx as f32, dz as f32);
            route.step_toward(dx, dz, dx.hypot(dz) * 12.);
            let other = 1 - layer;
            check_layer(&route, slot.app(), other);
            let landing = route.director.controlled_role_position().unwrap();
            let component = route.manager.scn_scene().unwrap();
            let scene = component.inner::<ScnScene>();
            let (u, v) = scene.nav().cell_at(other, &landing).unwrap();
            let floor = scene.nav().get(other, u, v).unwrap();
            assert!(floor.distance_to_border > 0);
            assert_eq!(landing.y, floor.height);
            assert!((landing.y - start.y).abs() <= 45.);
            drop(component);
            drop(route);
            let route = load();
            for _ in 0..3 {
                route.tick(1. / 30.);
            }
            check_layer(&route, slot.app(), other);
            let restored = route.director.controlled_role_position().unwrap();
            assert_eq!(Vec3::sub(&restored, &landing).norm2(), 0.);
            route.step_toward(dx, dz, 6.);
            let next = route.director.controlled_role_position().unwrap();
            assert!(Vec3::sub(&next, &restored).norm2() > 1., "{restored:?}");
            check_layer(&route, slot.app(), other);
            if map == "M22" && block == "4" {
                // The old projection landed behind the return strip.
                // Continue across it in small steps after loading.
                for _ in 0..3 {
                    route.step_toward(dx, dz, 6.);
                    check_layer(&route, slot.app(), other);
                }
                let comp = route.manager.scn_scene().unwrap();
                let p = route.director.controlled_role_position().unwrap();
                assert!(!comp.inner::<ScnScene>().test_nav_layer_trigger(other, &p));
            }
            if map == "Q02" {
                // Finish walking off both overlapping strips, then return.
                route.step_toward(0., 1., 12.);
                route.step_toward(1., 0., 12.);
                check_layer(&route, slot.app(), other);
                route.step_toward(-1., -1., 12. * std::f32::consts::SQRT_2);
                check_layer(&route, slot.app(), layer);
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_pawnshop_timeout_restarts_then_outfit_wins_once() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("Q01".into(), "ya".into());
        seed.set_position(Vec3::new(4.0148926, 0.5424249, -945.37103));
        seed.set_global(i16::MIN, 30901);
        seed.hide_fight_elapsed = Some(179.);
        seed.try_save(1).unwrap();
        let calls = Entrances::default();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        let count = |pid| calls.0.borrow().iter().filter(|&&id| id == pid).count();
        assert_eq!((count(1701), count(1702)), (0, 0));
        for _ in 0..40 {
            route.tick(1. / 30.);
            if count(1702) > 0 { break; }
        }
        route.play_story_battles(30901, &[]);
        assert_eq!((count(1701), count(1702)), (0, 1));
        {
            let mut vm = route.director.sce_vm_mut();
            let mut state = vm.global_state_mut().persistent_state_mut();
            assert!(state.hide_fight_elapsed.is_some_and(|t| t < 1.));
            state.hide_fight_elapsed = Some(179.99);
            assert!(state.grant_world_item(6310, &assets.stats_data()));
        }
        route.play_story_battles(30902, &[]);
        assert_eq!((count(1701), count(1702)), (1, 1));
        let vm = route.director.sce_vm();
        let state = vm.global_state().persistent_state();
        assert_eq!(state.hide_fight_elapsed, None);
        assert_eq!(state.inventory().quantity(6310), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_warehouse_ladder_repeated_confirm_does_not_restart_the_wait() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let route = pointer_tests::from_cell(
            &slot, assets, ui, "Q01", "yn12", (114, 18), calls.clone(),
        );
        // The ladder script waits for one second with field input still
        // enabled. A second press used to push a fresh invocation every time.
        for frame in 0..1200 {
            if frame % 4 == 0 {
                route.input.borrow().tap(Key::GamePadEast);
            }
            route.tick(1. / 30.);
            route.input.borrow().end_frame();
            if !route.director.is_loading() && !route.director.sce_vm().is_busy()
                && calls.0.borrow().contains(&155)
            {
                break;
            }
        }
        assert_eq!(calls.0.borrow().iter().filter(|&&id| id == 155).count(), 1);
        assert!(!route.director.sce_vm().is_busy());
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert_eq!(scene.sub_name(), "ya");
        assert_eq!(route.director.sce_vm().global_state().persistent_state().nav_layer(), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_script_ladders_reach_their_destination_once() {
    with_scene_assets(|assets, ui| {
        for (map, block, layer, x, z, pid, dest, target_layer) in [
            ("M02", "3", 0, 4, 29, 105, "4", 0),
            ("M08", "1a", 1, 99, 41, 115, "1b", 0),
            ("M08", "1a", 1, 17, 47, 113, "1b", 0),
            ("M08", "1b", 0, 14, 47, 114, "1a", 1),
            ("M08", "1b", 0, 98, 42, 116, "1a", 1),
            ("M08", "4", 0, 120, 70, 118, "2", 0),
            ("M08", "2", 0, 170, 23, 117, "4", 0),
            ("Q01", "yn12", 0, 121, 19, 155, "ya", 1),
        ] {
            eprintln!("ladder {map}/{block} layer {layer} via {pid}");
            let slot = TestSlot::new();
            let mut seed = PersistentState::new(slot.app().into());
            seed.set_scene_name(map.into(), block.into());
            seed.stats_mut().fill_all_resources(&assets.stats_data());
            seed.set_nav_layer(layer);
            let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
            manager.push_scene(assets.load_scn(map, block));
            {
                let component = manager.scn_scene().unwrap();
                let scene = component.inner::<ScnScene>();
                let origin = scene.nav_min_coord(layer);
                let floor = scene.nav().get(layer, x, z).unwrap();
                assert!(floor.distance_to_border > 0);
                seed.set_position(Vec3::new(
                    origin.x + (x as f32 + 0.5) * 12.,
                    floor.height,
                    origin.z + (z as f32 + 0.5) * 12.,
                ));
            }
            manager.pop_scene();
            seed.try_save(1).unwrap();
            let calls = Entrances::default();
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
            );
            let press = || {
                route.input.borrow().tap(Key::GamePadEast);
                route.tick(1. / 30.);
                route.input.borrow().end_frame();
            };
            if pid == 117 {
                // M08/2 starts locked. Its entry script checks switch 13 in
                // M08/3. A save/load before using that switch must not open it.
                route.director.sce_vm_mut().call_proc(1501);
                route.tick(1. / 30.);
                press();
                assert!(!calls.0.borrow().contains(&pid));
                manager.push_scene(assets.load_scn("M08", "3"));
                manager.scn_scene().unwrap().inner::<ScnScene>().snapshot_mechanisms(&mut seed);
                manager.pop_scene();
                let mut switches = seed.mechanism_states("M08", "3").unwrap().clone();
                switches.get_mut(&13).unwrap().switched = 1;
                route.director.sce_vm_mut().global_state_mut().persistent_state_mut()
                    .set_mechanism_states("M08", "3", switches);
                route.director.sce_vm_mut().call_proc(1501);
                route.tick(1. / 30.);
            }
            assert!(!calls.0.borrow().contains(&pid));
            press();
            for _ in 0..1200 {
                if !route.director.sce_vm().is_busy() {
                    break;
                }
                route.tick(1. / 30.);
            }
            assert_eq!(calls.0.borrow().iter().filter(|&&p| p == pid).count(), 1);
            assert!(!route.director.sce_vm().is_busy());
            let component = route.manager.scn_scene().unwrap();
            let scene = component.inner::<ScnScene>();
            assert!(scene.name().eq_ignore_ascii_case(map));
            assert!(scene.sub_name().eq_ignore_ascii_case(dest));
            check_layer(&route, slot.app(), target_layer);
            let p = route.director.controlled_role_position().unwrap();
            assert!(scene.get_distance_to_border_by_scene_coord(target_layer, &p) > 0., "{p:?}");
            assert!([(12., 0.), (-12., 0.), (0., 12.), (0., -12.)].into_iter().any(|(i, j)| {
                let to = Vec3::new(p.x + i, p.y, p.z + j);
                let next = scene.walk_player(target_layer, p, to);
                Vec3::sub(&p, &next).norm2() > 1.
            }), "no exit from {p:?}");
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_script_layer_only_tracks_the_controlled_role() {
    use crate::scripting::sce::commands::{SceCommandRoleCtrl, SceCommandRoleSetPos};

    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.try_save(1).unwrap();
        let route =
            Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let set = |role, layer| {
            ui.update(1. / 30., |frame| {
                let mut vm = route.director.sce_vm_mut();
                assert!(SceCommandRoleSetLayer::new(role, layer).update(
                    route.manager.clone(),
                    frame,
                    vm.state_mut(),
                    0.
                ));
            });
        };
        set(1, 1);
        check_layer(&route, slot.app(), 0);
        let control = |role| {
            ui.update(1. / 30., |frame| {
                let mut vm = route.director.sce_vm_mut();
                assert!(SceCommandRoleCtrl::new(role).update(
                    route.manager.clone(),
                    frame,
                    vm.state_mut(),
                    0.
                ));
            });
            assert_eq!(
                route
                    .director
                    .sce_vm()
                    .global_state()
                    .persistent_state()
                    .role_controlled(),
                role
            );
        };
        ui.update(1. / 30., |frame| {
            assert!(SceCommandRoleSetPos::new(1, 39, 94).update(
                route.manager.clone(),
                frame,
                route.director.sce_vm_mut().state_mut(),
                0.
            ));
        });
        check_layer(&route, slot.app(), 0);
        control(1);
        // SCE 204 copies the outgoing player's pose and layer over role 1's.
        check_layer(&route, slot.app(), 0);
        set(-1, 1);
        check_layer(&route, slot.app(), 1);
        control(0);
        check_layer(&route, slot.app(), 1);
        set(0, 0);
        check_layer(&route, slot.app(), 0);
        // An older file may refer to a layer the current block lacks.
        {
            let mut props = route.director.props_mut();
            props
                .sce_vm
                .global_state_mut()
                .persistent_state_mut()
                .set_nav_layer(99);
            props.restore_scene();
        }
        check_layer(&route, slot.app(), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_script_control_hands_off_pose_but_loading_keeps_the_saved_player() {
    use crate::scripting::sce::commands::SceCommandRoleCtrl;

    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.party_mut().set_in_team(2, true);
        seed.try_save(1).unwrap();
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let route = load();
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let control = |id| {
            ui.update(1. / 30., |frame| {
                assert!(SceCommandRoleCtrl::new(id).update(
                    route.manager.clone(),
                    frame,
                    route.director.sce_vm_mut().state_mut(),
                    0.
                ));
            });
        };
        let landing = scene.nav_coord_to_scene_coord(1, 39., 94.);
        for from in 0..5 {
            for to in 0..5 {
                for layer in 0..=1 {
                    control(from);
                    let source = scene.get_role_entity(from).unwrap();
                    let target = scene.get_role_entity(to).unwrap();
                    let source_ctrl = RoleController::get_role_controller(source.clone()).unwrap();
                    let target_ctrl = RoleController::get_role_controller(target.clone()).unwrap();
                    target_ctrl
                        .inner::<RoleController>()
                        .set_nav_layer(1 - layer);
                    target
                        .transform()
                        .borrow_mut()
                        .set_position(&Vec3::new(7., 8., 9.));
                    source_ctrl.inner::<RoleController>().set_nav_layer(layer);
                    source
                        .transform()
                        .borrow_mut()
                        .set_position(&landing)
                        .look_at(&Vec3::new(landing.x + 1., landing.y, landing.z + 1.));
                    let pose = *source.transform().borrow().matrix();
                    control(to);
                    assert_eq!(
                        source_ctrl.inner::<RoleController>().is_active(),
                        from == to
                    );
                    assert!(target_ctrl.inner::<RoleController>().is_active());
                    assert_eq!(target_ctrl.inner::<RoleController>().nav_layer(), layer);
                    for row in 0..4 {
                        assert_eq!(target.transform().borrow().matrix()[row], pose[row]);
                    }
                    let vm = route.director.sce_vm();
                    let s = vm.global_state().persistent_state();
                    assert_eq!(s.role_controlled(), to);
                    assert_eq!(s.nav_layer(), layer);
                    assert_eq!(Vec3::sub(&s.position(), &landing).norm(), 0.);
                    assert_eq!(s.battle_fields(), seed.battle_fields());
                }
            }
        }
        control(2);
        check_layer(&route, slot.app(), 1);
        let before = heading(&route);
        drop(component);
        drop(route);
        let route = load();
        check_heading(&route, before);
        let vm = route.director.sce_vm();
        assert_eq!(vm.global_state().role_controlled(), 2);
        let restored = route.director.controlled_role_position().unwrap();
        assert_eq!(Vec3::sub(&restored, &landing).norm(), 0.);
        check_layer(&route, slot.app(), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_penglai_npc_headings_and_legacy_turns() {
    with_scene_assets(|assets, _| {
        for (room, expected) in [
            ("Q04", &[(23, 96_f32), (24, 94.), (25, 0.), (19, -27.)][..]),
            ("N01", &[(11, 315.)][..]),
            ("N03", &[(11, 315.)][..]),
        ] {
            let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
            manager.push_scene(assets.load_scn("Q04", room));
            let comp = manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let check = |id, degrees: f32| {
                let actor = scene.get_role_entity(id).unwrap();
                let m = *actor.transform().borrow().matrix();
                let (x, z) = degrees.to_radians().sin_cos();
                assert!((m[0][2] + x).abs() < 0.00001, "{room} #{id} X");
                assert!((m[2][2] + z).abs() < 0.00001, "{room} #{id} Z");
            };
            let mut state = PersistentState::new("OpenPAL3".into());
            state.set_scene_name("Q04".into(), room.into());
            scene.bind_current_roles(&mut state);
            let mut old = serde_json::to_value(&state).unwrap();
            old["current_roles"].as_object_mut().unwrap().remove("npc_facing_version");
            for &(id, degrees) in expected {
                check(id, degrees);
                let row = old["current_roles"]["actors"].as_array_mut().unwrap().iter_mut()
                    .find(|r| r["id"] == id).unwrap();
                row["facing_degrees"] = (-degrees).rem_euclid(360.).into();
            }
            let mut migrated: PersistentState = serde_json::from_value(old.clone()).unwrap();
            scene.bind_current_roles(&mut migrated);
            for &(id, degrees) in expected {
                check(id, degrees);
            }
            if room == "N03" {
                // A new save can legitimately turn Shangfengzi to 45°.
                let mut current = serde_json::to_value(&migrated).unwrap();
                current["current_roles"]["actors"][0]["facing_degrees"] = 45.into();
                let mut saved: PersistentState = serde_json::from_value(current).unwrap();
                scene.bind_current_roles(&mut saved);
                check(11, 45.);
                // The legacy checkpoint after Q04/1002 already faces the party.
                old["current_roles"]["actors"][0]["facing_degrees"] = 252.6.into();
                let mut turned: PersistentState = serde_json::from_value(old).unwrap();
                scene.bind_current_roles(&mut turned);
                check(11, 252.6);
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_script_turn_adds_degrees_to_each_absolute_direction() {
    use crate::scripting::sce::commands::{SceCommandRoleSetFace, SceCommandRoleTurnFace};

    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.try_save(1).unwrap();
        let route =
            Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        ui.update(1. / 30., |frame| {
            let mut vm = route.director.sce_vm_mut();
            for role in (-1..=5).chain([11]) {
                let actor = route.manager.get_resolved_role(vm.state(), role).unwrap();
                for direction in 0..8 {
                    for turn in [-450, -90, -45, -17, 0, 45, 90, 450] {
                        SceCommandRoleSetFace::new(role, direction).update(
                            route.manager.clone(),
                            frame,
                            vm.state_mut(),
                            0.,
                        );
                        SceCommandRoleTurnFace::new(role, turn).update(
                            route.manager.clone(),
                            frame,
                            vm.state_mut(),
                            0.,
                        );
                        let pose = *actor.transform().borrow().matrix();
                        let heading = ((direction * 45 + turn) as f32).to_radians();
                        assert!(
                            (-pose[0][2] - heading.sin()).abs() < 0.00001,
                            "role {role} direction {direction} turn {turn}"
                        );
                        assert!((-pose[2][2] - heading.cos()).abs() < 0.00001);
                    }
                }
            }
        });
        // A final turn by a different actor must not change the player's save.
        ui.update(1. / 30., |frame| {
            let mut vm = route.director.sce_vm_mut();
            SceCommandRoleSetFace::new(-1, 0).update(
                route.manager.clone(),
                frame,
                vm.state_mut(),
                0.,
            );
            SceCommandRoleTurnFace::new(0, 17).update(
                route.manager.clone(),
                frame,
                vm.state_mut(),
                0.,
            );
            SceCommandRoleSetFace::new(1, 5).update(
                route.manager.clone(),
                frame,
                vm.state_mut(),
                0.,
            );
        });
        check_layer(&route, slot.app(), 0);
        drop(route);
        let route =
            Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let angle = 17_f32.to_radians();
        check_heading(&route, [angle.sin(), angle.cos()]);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_ladder_pad_and_pointer_climb_both_ways_and_save_walkable_landings() {
    use crate::openpal3::scene::ClickTarget;

    with_scene_assets(|assets, ui| {
        let mut climbs = 0;
        for (map, block, a, b, other_layer) in [
            ("M02", "1", (230, 50), (236, 50), 0),
            ("M02", "1", (102, 144), (95, 140), 0),
            ("M02", "1", (48, 76), (40, 77), 0),
            ("M03", "1", (376, 277), (365, 278), 0),
            ("M03", "1", (322, 275), (313, 276), 0),
            ("M06", "1", (42, 93), (36, 89), 0),
            ("M08", "1a", (49, 38), (45, 48), 1),
            ("M08", "1a", (107, 50), (114, 52), 1),
            ("M08", "1b", (36, 41), (32, 27), 1),
            ("M10", "2", (231, 176), (240, 190), 1),
            ("M10", "2", (15, 168), (25, 182), 1),
            ("M10", "2", (233, 92), (243, 106), 1),
            ("M10", "2", (118, 109), (121, 112), 1),
            ("M10", "5", (222, 249), (210, 227), 1),
            ("M10", "5", (235, 58), (217, 40), 1),
            ("M10", "5", (236, 136), (220, 119), 1),
            ("M10", "5", (240, 195), (226, 172), 1),
            ("M10", "5", (204, 29), (190, 17), 1),
            ("M10", "5", (144, 20), (128, 5), 1),
            ("M10", "5", (45, 66), (41, 57), 1),
            ("M10", "5", (133, 249), (125, 224), 1),
            ("M10", "5", (80, 252), (72, 227), 1),
            ("M10", "5", (43, 212), (37, 187), 1),
            ("M10", "5", (14, 140), (13, 118), 1),
            ("M10", "5", (170, 121), (157, 99), 1),
            ("M11", "2", (98, 203), (106, 176), 0),
            ("M11", "2", (178, 243), (178, 235), 0),
            ("M11", "2", (109, 115), (113, 121), 0),
            ("M15", "a", (47, 46), (3, 15), 1),
            ("M15", "c", (13, 76), (28, 106), 1),
            ("M15", "c1", (12, 46), (29, 16), 1),
            ("M15", "c1", (45, 107), (75, 95), 1),
            ("M18", "1", (151, 48), (147, 42), 0),
            ("M18", "1", (306, 121), (312, 128), 0),
            ("M18", "1", (145, 151), (152, 156), 0),
            ("M18", "1", (45, 265), (47, 272), 0),
            ("M18", "1", (53, 385), (44, 385), 0),
            ("M18", "1", (305, 325), (298, 326), 0),
            ("M18", "1", (245, 433), (247, 441), 0),
            ("M18", "1", (189, 422), (188, 429), 0),
            ("M18", "1", (175, 83), (170, 76), 0),
            ("M25", "2", (90, 110), (45, 103), 1),
            ("M25", "2", (256, 78), (202, 80), 1),
            ("M25", "2", (223, 71), (164, 55), 1),
        ] {
            let slot = TestSlot::new();
            let mut seed = PersistentState::new(slot.app().into());
            seed.set_scene_name(map.into(), block.into());
            seed.stats_mut().fill_all_resources(&assets.stats_data());
            seed.try_save(1).unwrap();
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), NoHooks,
            );
            let component = route.manager.scn_scene().unwrap();
            let scene = component.inner::<ScnScene>();
            let role = route.manager.get_resolved_role(route.director.sce_vm().state(), -1).unwrap();
            let controller = RoleController::get_role_controller(role).unwrap();
            eprintln!("ladder {map}/{block} {a:?} -> {b:?}");
            if map == "M06" {
                scene.set_mechanism_active(3, true);
            }
            let origin = scene.nav_min_coord(0);
            let from = Vec3::new(
                origin.x + (a.0 as f32 + 0.5) * 12.,
                scene.nav().get(0, a.0, a.1).unwrap().height,
                origin.z + (a.1 as f32 + 0.5) * 12.,
            );
            assert!(route.director.teleport_controlled_role(from));
            route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
            for (pointer, source, target, expected) in [
                (false, 0, other_layer, b), (false, other_layer, 0, a),
                (true, 0, other_layer, b), (true, other_layer, 0, a),
            ] {
                let from = route.director.controlled_role_position().unwrap();
                let Some(LadderTestResult::Traverse { id, landing, .. }) = scene.test_ladder(source, &from)
                else { panic!("missing ladder {map}/{block} {from:?} -> {expected:?}") };
                assert_eq!(scene.nav().cell_at(target, &landing), Some(expected));
                let clip = if from.y < landing.y { "c05" } else { "c052" };
                if pointer {
                    route.tick(1. / 30.);
                    let (start, end) = ScnScene::ladder_span(from, landing);
                    // M11/2 spans over 1600 units. Aim at a rung near
                    // this end so the camera can see it from both banks.
                    let len = Vec3::sub(&end, &start).norm();
                    let p = Vec3::lerp(&start, &end, (32. / len).min(0.1));
                    let tap = pointer_tests::project(&route, p);
                    let size = ui.imgui_context().context_mut().io().display_size;
                    let pick = scene.pick_field(source, 0, tap.map(f32::floor), size);
                    assert!(matches!(pick, Some(ClickTarget::Ladder(hit)) if hit == id),
                        "{map}/{block} #{id} from {from:?}: {pick:?}");
                    pointer_tests::click(&route, tap);
                } else {
                    route.input.borrow().tap(Key::GamePadEast);
                    route.tick(1. / 30.);
                    route.input.borrow().end_frame();
                }
                assert!(route.director.props.borrow().ladder.is_some(), "{map} {expected:?}");
                let mut intermediate = 0;
                for i in 0..720 {
                    if i == 10 {
                        route.input.borrow().tap(Key::GamePadEast);
                    }
                    route.tick(1. / 30.);
                    route.input.borrow().end_frame();
                    if route.director.props.borrow().ladder.is_none() {
                        break;
                    }
                    let p = route.director.controlled_role_position().unwrap();
                    if (p.y - landing.y).abs() > 2. && (p.y - from.y).abs() > 2. {
                        assert_eq!(controller.inner::<RoleController>().active_animation_name(), clip);
                        intermediate += 1;
                    }
                }
                assert!(intermediate >= 10 && route.director.props.borrow().ladder.is_none());
                let pos = route.director.controlled_role_position().unwrap();
                assert_eq!([pos.x, pos.y, pos.z], [landing.x, landing.y, landing.z]);
                assert!(scene.get_distance_to_border_by_scene_coord(target, &pos) > 0.);
                check_layer(&route, slot.app(), target);
                assert!([(12., 0.), (-12., 0.), (0., 12.), (0., -12.)].into_iter().any(|(dx, dz)| {
                    let walk = scene.walk_player(target, pos, Vec3::new(pos.x + dx, pos.y, pos.z + dz));
                    scene.nav().cell_at(target, &walk) != Some(expected)
                }), "no way off {map} {expected:?}");
                // Exercise the real field input gate as well as the terrain query.
                let mut walked = false;
                for key in [Key::GamePadDPadRight, Key::GamePadDPadLeft, Key::GamePadDPadUp, Key::GamePadDPadDown] {
                    route.input.borrow().press_down(key);
                    for _ in 0..3 {
                        route.tick(1. / 30.);
                        route.input.borrow().end_frame();
                    }
                    route.input.borrow().release(key);
                    route.input.borrow().end_frame();
                    let next = route.director.controlled_role_position().unwrap();
                    walked = scene.nav().cell_at(target, &next) != Some(expected)
                        && scene.get_distance_to_border_by_scene_coord(target, &next) > 0.;
                    assert!(route.director.teleport_controlled_role(pos));
                    if walked { break; }
                }
                assert!(walked, "pad input stuck at {map} {expected:?}");
                climbs += 1;
                let old = scene.nav_coord_to_scene_coord(target, expected.0 as f32, expected.1 as f32);
                let stuck = scene.get_distance_to_border_by_scene_coord(target, &old) == 0.;
                if map == "M02" {
                    assert_eq!(stuck, matches!(expected, (236, 50) | (102, 144)));
                }
                assert_eq!(scene.restore_ladder_landing(target, old).is_some(), stuck);
                if stuck {
                    let mut props = route.director.props.borrow_mut();
                    props.sce_vm.global_state_mut().persistent_state_mut().set_position(old);
                    props.restore_scene();
                    drop(props);
                    assert_eq!(scene.nav().cell_at(target, &route.director.controlled_role_position().unwrap()), Some(expected));
                    check_layer(&route, slot.app(), target);
                }
            }
        }
        assert_eq!(climbs, 44 * 4);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_shop_cancel_held_confirm_and_reload_apply_each_trade_once() {
    use crate::scripting::sce::commands::SceCommandOpenShop;

    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        let data = assets.stats_data();
        seed.stats_mut().fill_all_resources(&data);
        seed.add_money(1000);
        assert!(seed.grant_world_item(6306, &data));
        assert!(seed.grant_world_item(6202, &data));
        seed.try_save(1).unwrap();
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let route = load();
        let open = || {
            let mut shop = SceCommandOpenShop::new(r"DealScript\dragShop\q01drag.txt".into());
            shop.initialize(
                route.manager.clone(),
                route.director.sce_vm_mut().state_mut(),
            );
            shop
        };
        let frame = |shop: &mut SceCommandOpenShop| {
            let shop = std::cell::RefCell::new(shop);
            let closed = std::cell::Cell::new(false);
            ui.update(1. / 30., |frame| {
                closed.set(shop.borrow_mut().update(
                    route.manager.clone(),
                    frame,
                    route.director.sce_vm_mut().state_mut(),
                    1. / 30.,
                ));
            });
            route.input.borrow().end_frame();
            closed.get()
        };
        let state = || {
            route
                .director
                .sce_vm()
                .global_state()
                .persistent_state()
                .clone()
        };
        let checkout = |shop: &mut SceCommandOpenShop| {
            let before = state().battle_fields();
            // Holding confirm on the list must not pay for the basket.
            for review in [true, false] {
                route.input.borrow().press_down(Key::GamePadEast);
                for _ in 0..3 {
                    assert!(!frame(shop));
                }
                route.input.borrow().release(Key::GamePadEast);
                assert!(!frame(shop));
                if review {
                    assert_eq!(state().battle_fields(), before);
                }
            }
        };
        let before = state().battle_fields();
        let mut shop = open();
        assert!(!frame(&mut shop));
        route.input.borrow().tap(Key::GamePadEast);
        route.input.borrow().tap(Key::GamePadSouth);
        assert!(frame(&mut shop));
        assert_eq!(state().battle_fields(), before);

        let mut shop = open();
        route.input.borrow().press_down(Key::GamePadEast);
        assert!(!frame(&mut shop));
        route.input.borrow().release(Key::GamePadEast);
        assert!(!frame(&mut shop));
        assert_eq!(state().battle_fields(), before);
        // Stage one unit without paying, then add another via the normal review path.
        route.input.borrow().tap(Key::GamePadL);
        assert!(!frame(&mut shop));
        assert_eq!(state().battle_fields(), before);
        route.input.borrow().tap(Key::GamePadNorth);
        assert!(!frame(&mut shop));
        route.input.borrow().tap(Key::GamePadSouth);
        assert!(!frame(&mut shop));
        assert_eq!(state().battle_fields(), before);
        checkout(&mut shop);
        route.input.borrow().tap(Key::Escape);
        assert!(frame(&mut shop));

        assert_eq!(data.item(6201).unwrap().price, 50);
        let purchased = state();
        assert_eq!(purchased.money(), 900);
        assert_eq!(
            purchased
                .inventory()
                .stacks()
                .iter()
                .map(|i| (i.id, i.count))
                .collect::<Vec<_>>(),
            [(6306, 1), (6202, 1), (6201, 2)]
        );
        purchased.try_save(1).unwrap();
        assert_eq!(
            PersistentState::try_load(slot.app(), 1)
                .unwrap()
                .battle_fields(),
            purchased.battle_fields()
        );

        // Sell the whole last row and hold confirm while the selection moves
        // back to 6202. The new row must not receive a second confirmation.
        let mut shop = open();
        assert!(!frame(&mut shop));
        for key in [
            Key::GamePadWest,
            Key::GamePadDPadDown,
            Key::GamePadDPadDown,
            Key::GamePadDPadRight,
        ] {
            route.input.borrow().tap(key);
            assert!(!frame(&mut shop));
        }
        checkout(&mut shop);
        route.input.borrow().tap(Key::GamePadSouth);
        assert!(frame(&mut shop));
        let mut expected = before;
        expected.money = 950;
        assert_eq!(state().battle_fields(), expected);

        // Native sale panel 3 truncates a one-coin tag to zero proceeds.
        let item = data.item(6509).unwrap();
        assert_eq!((item.category, item.price), (12, 1));
        assert!(
            route
                .director
                .sce_vm_mut()
                .global_state_mut()
                .persistent_state_mut()
                .grant_world_item(6509, &data)
        );
        let mut shop = open();
        assert!(!frame(&mut shop));
        for key in [Key::GamePadWest, Key::GamePadDPadDown] {
            route.input.borrow().tap(key);
            assert!(!frame(&mut shop));
        }
        checkout(&mut shop);
        route.input.borrow().tap(Key::GamePadSouth);
        assert!(frame(&mut shop));
        assert_eq!(state().money(), 950);
        assert_eq!(state().battle_fields(), expected);
        state().try_save(1).unwrap();
        drop(route);
        let restored = load();
        assert_eq!(
            restored
                .director
                .sce_vm()
                .global_state()
                .persistent_state()
                .battle_fields(),
            expected
        );
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_pickup_save_during_animation_and_after_claim_grants_one_reward() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let data = assets.stats_data();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "1".into());
        seed.stats_mut().fill_all_resources(&data);
        seed.add_money(281);
        assert!(seed.grant_world_item(8101, &data));
        assert!(seed.trade_shop_item(6202, data.item(6202).unwrap().price, 1, true));
        seed.try_save(1).unwrap();

        let sounds = Arc::new(AtomicUsize::new(0));
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg011", sounds.clone(), NoHooks);
        let snapshot = |route: &Route| {
            route
                .director
                .sce_vm()
                .global_state()
                .persistent_state()
                .clone()
        };
        let interact = |route: &Route| {
            route.input.borrow().tap(Key::F);
            route.tick(1. / 30.);
            route.input.borrow().end_frame();
        };
        let route = load();
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        // Approach the path beside the blocked mesh origin.
        let mut pos = scene
            .get_root_object(83)
            .unwrap()
            .transform()
            .borrow()
            .position();
        pos.z -= 40.;
        pos.y = scene.get_height(0, scene.scene_coord_to_nav_coord(0, &pos));
        assert!(route.director.teleport_controlled_role(pos));
        interact(&route);
        for _ in 0..120 {
            route.tick(1. / 30.);
            if sounds.load(Ordering::Relaxed) > 0 {
                break;
            }
        }
        assert_eq!(sounds.load(Ordering::Relaxed), 1);
        assert!(scene.mechanism_input_locked());
        route.tick(1. / 15.);
        let pending = snapshot(&route);
        assert_eq!(pending.battle_fields(), seed.battle_fields());
        assert!(
            pending.mechanism_states("M01", "1").unwrap()[&83]
                .animation_time
                .is_some_and(|t| t > 0.)
        );
        // Exercise the file path directly even while the menu is locked.
        pending.try_save(1).unwrap();
        drop(component);
        drop(route);

        let route = load();
        for _ in 0..120 {
            route.tick(1. / 30.);
            let vm = route.director.sce_vm();
            if vm
                .global_state()
                .persistent_state()
                .inventory()
                .quantity(8101)
                == 2
            {
                break;
            }
        }
        assert!(seed.grant_world_item(8101, &data));
        let claimed = snapshot(&route);
        assert_eq!(claimed.battle_fields(), seed.battle_fields());
        assert!(!claimed.object_visibility("M01", "1").unwrap()[&83]);
        assert_eq!(sounds.load(Ordering::Relaxed), 1);
        claimed.try_save(1).unwrap();
        drop(route);

        let route = load();
        assert!(route.director.teleport_controlled_role(pos));
        interact(&route);
        for _ in 0..120 {
            route.tick(1. / 30.);
        }
        let repeated = snapshot(&route);
        assert_eq!(repeated.battle_fields(), seed.battle_fields());
        assert!(!repeated.object_visibility("M01", "1").unwrap()[&83]);
        assert_eq!(sounds.load(Ordering::Relaxed), 1);
        repeated.try_save(1).unwrap();
        let saved = PersistentState::try_load(slot.app(), 1).unwrap();
        assert_eq!(saved.battle_fields(), seed.battle_fields());
        drop(route);

        // PC M01/1 object 83 can be complete with one use still recorded,
        // an empty bag stack and both copies worn in the accessory slots.
        let mut equipped = saved;
        for slot_id in [3, 4] {
            assert!(equipped.equip_item(0, slot_id, 8101, &data));
        }
        assert_eq!(equipped.inventory().quantity(8101), 0);
        equipped.try_save(1).unwrap();
        let route = load();
        assert!(route.director.teleport_controlled_role(pos));
        interact(&route);
        for _ in 0..120 {
            route.tick(1. / 30.);
        }
        let restored = snapshot(&route);
        assert_eq!(restored.battle_fields(), equipped.battle_fields());
        let object = &restored.mechanism_states("M01", "1").unwrap()[&83];
        assert_eq!(object.remaining, 1);
        assert!(
            object
                .platform
                .as_ref()
                .unwrap()
                .pickup
                .as_ref()
                .unwrap()
                .claimed
        );
        assert!(!restored.object_visibility("M01", "1").unwrap()[&83]);
        assert_eq!(sounds.load(Ordering::Relaxed), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_load_scene_commits_the_destination_layer_before_the_first_field_tick() {
    use crate::scripting::sce::commands::{SceCommandLoadScene, SceCommandRoleSetPos};
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.set_nav_layer(1);
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.add_money(281);
        seed.try_save(1).unwrap();
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let route = load();
        check_layer(&route, slot.app(), 1);

        let command = std::cell::RefCell::new(SceCommandLoadScene::new("M01".into(), "1".into()));
        let done = std::cell::Cell::new(false);
        for _ in 0..1200 {
            ui.update(1. / 30., |frame| {
                let mut vm = route.director.sce_vm_mut();
                done.set(command.borrow_mut().update(
                    route.manager.clone(),
                    frame,
                    vm.state_mut(),
                    1. / 30.,
                ));
                if done.get() {
                    assert!(SceCommandRoleSetPos::new(-1, 40, 60).update(
                        route.manager.clone(),
                        frame,
                        vm.state_mut(),
                        0.
                    ));
                }
            });
            if done.get() {
                break;
            }
        }
        assert!(done.get());
        check_layer(&route, slot.app(), 0);
        let saved = PersistentState::try_load(slot.app(), 1).unwrap();
        assert_eq!(saved.sub_scene_name().as_deref(), Some("1"));
        assert!(saved.mechanism_states("M01", "3").is_some());
        assert_eq!(saved.battle_fields(), seed.battle_fields());
        drop(route);
        let route = load();
        check_layer(&route, slot.app(), 0);
        let p = saved.position();
        let restored = route.director.controlled_role_position().unwrap();
        assert_eq!([p.x, p.y, p.z], [restored.x, restored.y, restored.z]);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_scripted_facing_survives_overlaps_backward_steps_and_handoffs() {
    use crate::scripting::sce::commands::{
        SceCommandHyFly, SceCommandRoleCtrl, SceCommandRoleFaceRole, SceCommandRoleMoveBack,
        SceCommandRoleMoveTo, SceCommandRolePathOut, SceCommandRolePathTo, SceCommandRoleSetFace,
        SceCommandRoleSetPos, SceCommandRoleTurnFace,
    };

    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.try_save(1).unwrap();
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let route = load();
        let actor = |id| {
            route.manager.get_resolved_role(route.director.sce_vm().state(), id).unwrap()
        };
        let run = |cmd: &mut dyn SceCommand, dt: f32| {
            cmd.initialize(route.manager.clone(), route.director.sce_vm_mut().state_mut());
            let cmd = RefCell::new(cmd);
            ui.update(1. / 30., |frame| {
                assert!(cmd.borrow_mut().update(
                    route.manager.clone(),
                    frame,
                    route.director.sce_vm_mut().state_mut(),
                    dt,
                ));
            });
        };
        let check = |id, x: f32, z: f32| {
            let pose = *actor(id).transform().borrow().matrix();
            assert!((-pose[0][2] - x).abs() < 0.00001);
            assert!((-pose[2][2] - z).abs() < 0.00001);
            assert!((pose[1][1] - 1.).abs() < 0.00001);
        };
        run(&mut SceCommandRoleSetPos::new(-1, 39, 94), 0.);
        run(&mut SceCommandRoleMoveTo::new(-1, 40, 95, 0), 1.);
        run(&mut SceCommandRoleSetFace::new(-1, 2), 0.);
        let at = actor(0).transform().borrow().position();
        let offset = |id, x, y, z| {
            let position = Vec3::add(&at, &Vec3::new(x, y, z));
            actor(id).transform().borrow_mut().set_position(&position);
        };

        // An exact alias, a stacked speaker on another floor and repeated
        // destinations have no new yaw. The following turn must still work.
        run(&mut SceCommandRoleFaceRole::new(-1, 0), 0.);
        check(0, 1., 0.);
        offset(1, 0., 40., 0.);
        run(&mut SceCommandRoleFaceRole::new(0, 1), 0.);
        check(-1, 1., 0.);
        run(&mut SceCommandRoleMoveTo::new(0, 40, 95, 0), 0.);
        run(&mut SceCommandRolePathTo::new(-1, 40, 95, 1), 0.);
        run(&mut SceCommandRoleTurnFace::new(0, 90), 0.);
        check(-1, 0., -1.);

        offset(11, -30., 100., 40.);
        run(&mut SceCommandRoleFaceRole::new(-1, 11), 0.);
        run(&mut SceCommandRoleFaceRole::new(11, -1), 0.);
        // Q05/1006 +4235 and +4459 contain 210(11, -180).
        run(&mut SceCommandRoleSetFace::new(11, -180), 0.);
        check(0, -0.6, 0.8);
        check(11, 0.6, -0.8);
        run(&mut SceCommandRoleSetPos::new(11, 39, 95), 0.);
        run(&mut SceCommandRolePathOut::new(11, 39, 95, 0), 0.);
        check(11, 0.6, -0.8);

        // Huaying (5) uses a separate flying position in the PC game.
        // Here HyFly updates the same entity that RoleFaceRole must resolve.
        run(&mut SceCommandHyFly::new(at.x + 40., at.y + 120., at.z - 30.), 0.);
        run(&mut SceCommandRoleFaceRole::new(5, -1), 0.);
        run(&mut SceCommandRoleFaceRole::new(-1, 5), 0.);
        check(5, -0.8, 0.6);
        check(0, 0.8, -0.6);

        // Walk backwards down a slope, step back along local +Z and
        // transfer control without introducing pitch into the new leader.
        offset(0, -12., 16., 0.);
        run(&mut SceCommandRolePathTo::new(-1, 40, 95, 2), 0.25);
        check(-1, -1., 0.);
        run(&mut SceCommandRoleMoveBack::new(-1, 8.), 0.);
        let moved = actor(0).transform().borrow().position();
        assert_eq!([moved.x, moved.y, moved.z], [at.x + 8., at.y, at.z]);
        run(&mut SceCommandRoleCtrl::new(1), 0.);
        run(&mut SceCommandRoleFaceRole::new(1, -1), 0.);
        check(-1, -1., 0.);
        check_layer(&route, slot.app(), 0);
        drop(route);
        check_heading(&load(), [-1., 0.]);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_scripted_walk_and_run_publish_only_the_players_destination() {
    use crate::scripting::sce::commands::{
        SceCommandRoleMoveTo, SceCommandRolePathTo, SceCommandRoleSetPos,
    };
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.try_save(1).unwrap();
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let route = load();
        let run = |cmd: &mut dyn SceCommand| {
            cmd.initialize(
                route.manager.clone(),
                route.director.sce_vm_mut().state_mut(),
            );
            let cmd = RefCell::new(cmd);
            ui.update(1. / 30., |frame| {
                assert!(cmd.borrow_mut().update(
                    route.manager.clone(),
                    frame,
                    route.director.sce_vm_mut().state_mut(),
                    0.5
                ));
            });
        };
        run(&mut SceCommandRoleSetPos::new(-1, 39, 94));
        run(&mut SceCommandRoleSetPos::new(1, 39, 94));
        for run_to in [false, true] {
            for role in [1, if run_to { 0 } else { -1 }] {
                if run_to {
                    run(&mut SceCommandRoleMoveTo::new(role, 40, 95, 0));
                } else {
                    run(&mut SceCommandRolePathTo::new(role, 39, 95, 0));
                }
                check_layer(&route, slot.app(), 0);
            }
        }
        let pos = route.director.controlled_role_position().unwrap();
        let before = heading(&route);
        check_heading(&route, [1., 0.]);
        drop(route);
        let route = load();
        let restored = route.director.controlled_role_position().unwrap();
        assert_eq!(Vec3::sub(&restored, &pos).norm(), 0.);
        check_heading(&route, before);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_save_restores_script_pools_after_equipment_for_every_role() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let data = assets.stats_data();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.stats_mut().fill_all_resources(&data);
        seed.add_money(281);
        assert!(seed.trade_shop_item(6202, 280, 1, true));
        assert!(seed.party_mut().set_in_team(1, true));
        assert!(seed.party_mut().set_in_team(1, false));
        let mut expected = seed.battle_fields();
        for id in 0..5 {
            let raw = seed.stats_mut();
            assert!(raw.set_script_resource(id, 0, i32::MAX));
            assert!(raw.set_script_resource(id, 1, i32::MIN));
            assert!(raw.set_script_resource(id, 2, id + 1));
            assert!(expected.stats.set_script_resource(id, 1, 0));
            assert!(expected.stats.set_script_resource(id, 2, id + 1));
        }
        seed.try_save(1).unwrap();
        // The slot reader and the live SCE command both preserve the raw values.
        let raw = PersistentState::try_load(slot.app(), 1).unwrap();
        assert_eq!(raw.battle_fields(), seed.battle_fields());

        for _ in 0..2 {
            let route = Route::load_with_audio(
                slot.app(),
                assets,
                ui,
                "wg005",
                Default::default(),
                NoHooks,
            );
            let vm = route.director.sce_vm();
            let live = vm.global_state().persistent_state();
            for id in 0..5 {
                assert_eq!(
                    live.stats().character(id).unwrap().current(),
                    expected.stats.character(id).unwrap().current(),
                    "role {id}"
                );
            }
            assert_eq!(live.battle_fields(), expected);
            live.try_save(1).unwrap();
        }
        assert_eq!(
            PersistentState::try_load(slot.app(), 1)
                .unwrap()
                .battle_fields(),
            expected
        );
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_bishan_remembers_local_encounters_across_sce_transitions_and_reload() {
    use crate::scripting::sce::commands::{SceCommandLoadScene, SceCommandObjNotLoad};
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "1".into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.try_save(1).unwrap();
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let enter = |route: &Route, block: &str| {
            let command = RefCell::new(SceCommandLoadScene::new("M01".into(), block.into()));
            let done = std::cell::Cell::new(false);
            for _ in 0..1200 {
                ui.update(1. / 30., |frame| {
                    done.set(command.borrow_mut().update(
                        route.manager.clone(),
                        frame,
                        route.director.sce_vm_mut().state_mut(),
                        1. / 30.,
                    ));
                });
                if done.get() {
                    return;
                }
            }
            panic!("scene load stalled entering M01/{block}");
        };
        let active = |route: &Route, id| {
            let component = route.manager.scn_scene().unwrap();
            let role = component.inner::<ScnScene>().get_role_entity(id).unwrap();
            let controller = RoleController::get_role_controller(role.clone()).unwrap();
            let active = controller.inner::<RoleController>().is_active();
            assert_eq!(role.visible(), active);
            active
        };
        let route = load();
        {
            let component = route.manager.scn_scene().unwrap();
            let scene = component.inner::<ScnScene>();
            for id in [11, 12, 13, 15, 16] {
                assert!(active(&route, id));
                scene.finish_encounter(id as u8, false);
                assert!(!active(&route, id));
            }
            scene.finish_encounter(19, true);
            assert!(!active(&route, 19));
        }
        // The file checkpoint also includes the patrol. Only a new
        // visit, via SCE LoadScene, should restore its authored state.
        route
            .director
            .sce_vm()
            .global_state()
            .persistent_state()
            .try_save(1)
            .unwrap();
        drop(route);
        let route = load();
        assert!(!active(&route, 12), "file load revived the patrol");
        assert!(!active(&route, 11));
        assert!(!active(&route, 19));
        enter(&route, "2");
        assert!(active(&route, 11), "same ID on a different map");
        assert!(!active(&route, 14));
        ui.update(1. / 30., |frame| {
            assert!(SceCommandObjNotLoad::new(11).update(
                route.manager.clone(),
                frame,
                route.director.sce_vm_mut().state_mut(),
                0.
            ));
        });
        enter(&route, "1");
        let check = |route: &Route| {
            for id in [11, 13, 15, 16] {
                assert!(!active(route, id), "defeated role {id} returned");
            }
            assert!(active(route, 12), "patrol 12 must respawn");
            assert!(!active(route, 19), "a successful escape also clears 19");
            assert!(active(route, 21), "an unrelated encounter must survive");
        };
        check(&route);
        // The new map must also have live bindings before its first tick.
        route
            .manager
            .scn_scene()
            .unwrap()
            .inner::<ScnScene>()
            .finish_encounter(14, true);
        route
            .director
            .sce_vm()
            .global_state()
            .persistent_state()
            .try_save(1)
            .unwrap();
        drop(route);
        let route = load();
        check(&route);
        assert!(!active(&route, 14));
        assert_eq!(
            route
                .director
                .sce_vm()
                .global_state()
                .persistent_state()
                .battle_fields(),
            seed.battle_fields()
        );
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_checkpoint_keeps_inactive_player_and_npc_poses_without_moving_the_leader() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("M01".into(), "3".into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.try_save(1).unwrap();
        let load =
            || Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), NoHooks);
        let route = load();
        let leader = route.director.controlled_role_position().unwrap();
        let snapshots = |route: &Route, write: bool| {
            let component = route.manager.scn_scene().unwrap();
            let scene = component.inner::<ScnScene>();
            for (id, x, z, proc_id) in [(2, 39., 94., 1121), (11, 40., 95., 1204)] {
                let entity = scene.get_role_entity(id).unwrap();
                let c = RoleController::get_role_controller(entity.clone()).unwrap();
                let role = c.inner::<RoleController>();
                let point = scene.nav_coord_to_scene_coord(1, x, z);
                let transform = entity.transform();
                if write {
                    role.set_active(false);
                    role.set_nav_layer(1);
                    role.set_proc_id(proc_id);
                    transform
                        .borrow_mut()
                        .set_position(&point)
                        .look_at(&Vec3::new(point.x + 1., point.y, point.z));
                } else {
                    assert!(!role.is_active() && !entity.visible());
                    assert_eq!(role.nav_layer(), 1, "layer of role {id}");
                    assert_eq!(role.proc_id(), proc_id);
                    let pose = transform.borrow();
                    assert!(Vec3::sub(&pose.position(), &point).norm() < 0.001);
                    assert!((pose.matrix()[0][2] + 1.).abs() < 0.00001);
                }
            }
        };
        snapshots(&route, true);
        let state = route
            .director
            .sce_vm()
            .global_state()
            .persistent_state()
            .clone();
        // The clone is a checkpoint. Later changes to live actors cannot alter it.
        let component = route.manager.scn_scene().unwrap();
        let other = component.inner::<ScnScene>().get_role_entity(2).unwrap();
        RoleController::get_role_controller(other)
            .unwrap()
            .inner::<RoleController>()
            .set_proc_id(9876);
        state.try_save(1).unwrap();
        drop(component);
        drop(route);
        for _ in 0..2 {
            let route = load();
            snapshots(&route, false);
            assert!(
                Vec3::sub(&route.director.controlled_role_position().unwrap(), &leader).norm()
                    < 0.001
            );
            let vm = route.director.sce_vm();
            let restored = vm.global_state().persistent_state();
            assert_eq!(restored.role_controlled(), 0);
            assert_eq!(restored.battle_fields(), seed.battle_fields());
            restored.try_save(1).unwrap();
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_checkpoint_matches_scn_order_without_applying_misaligned_groups() {
    with_scene_assets(|assets, _| {
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        manager.push_scene(assets.load_scn("q03", "q03"));
        let component = manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let mut seed = PersistentState::new("OpenPAL3".into());
        seed.set_scene_name("q03".into(), "q03".into());
        scene.bind_current_roles(&mut seed);
        let baseline = serde_json::to_value(seed).unwrap();
        let actors = &baseline["current_roles"]["actors"];
        assert_eq!(
            [0, 1, 2].map(|i: usize| actors[i]["id"].as_u64().unwrap()),
            [12, 13, 11]
        );
        // A matching prefix must not partially overwrite the scene if a
        // later ordinal no longer matches. Players are a separate group.
        for (change, player_proc) in [("short", 9021), ("reordered", 9024), ("hole", 9025)] {
            let mut saved = baseline.clone();
            saved["current_roles"]["players"][2]["procedure"] = player_proc.into();
            let rows = saved["current_roles"]["actors"].as_array_mut().unwrap();
            rows[0]["procedure"] = 9022.into();
            rows[2]["procedure"] = 9023.into();
            match change {
                "short" => {
                    rows.pop();
                }
                "reordered" => rows.swap(1, 2),
                _ => rows[1] = serde_json::Value::Null,
            }
            let mut state: PersistentState = serde_json::from_value(saved).unwrap();
            scene.bind_current_roles(&mut state);
            let after = serde_json::to_value(state).unwrap();
            assert_eq!(
                after["current_roles"]["players"][2]["procedure"],
                player_proc
            );
            let restored = &after["current_roles"]["actors"];
            if change == "hole" {
                assert_eq!(restored[0]["procedure"], 9022);
                assert_eq!(restored[1], actors[1]);
                assert_eq!(restored[2]["procedure"], 9023);
            } else {
                assert_eq!(restored, actors, "{change}");
            }
        }
        drop(component);
        manager.unload_all_scenes();
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_q01_wake_retries_scene_and_nav_before_replacing_yn10a() {
    use crate::scripting::sce::commands::SceCommandLoadScene;
    use mini_fs::{Entries, MiniFs, Store};
    use std::{cell::Cell, io, path::Path};

    // Delay both files in turn, as if the volume were not yet ready. The
    // archive reader's own descriptor recovery has separate tests in packfs.
    struct WakeFs {
        inner: Rc<MiniFs>,
        failures: Rc<Cell<usize>>,
    }
    impl Store for WakeFs {
        type File = mini_fs::File;
        fn open_path(&self, path: &Path) -> io::Result<Self::File> {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let step = self.failures.get();
            if (step == 0 && name.eq_ignore_ascii_case("y.scn"))
                || (step == 1 && name.eq_ignore_ascii_case("y.nav"))
            {
                self.failures.set(step + 1);
                return Err(io::ErrorKind::NotConnected.into());
            }
            self.inner.open_path(&Path::new("/").join(path))
        }
        fn entries_path(&self, path: &Path) -> io::Result<Entries<'_>> {
            self.inner.entries_path(&Path::new("/").join(path))
        }
    }

    with_scene_assets(|assets, ui| {
        let failures = Rc::new(Cell::new(2));
        let fs = MiniFs::new(false).mount("/", WakeFs {
            inner: assets.vfs_rc(),
            failures: failures.clone(),
        });
        let assets = Rc::new(AssetManager::new(Rc::new(UnusedFactory), Rc::new(fs)));
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("Q01".into(), "yn10a".into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.add_money(281);
        seed.try_save(1).unwrap();
        let route = Route::load_with_audio(
            slot.app(), &assets, ui, "wg005", Default::default(), NoHooks,
        );
        let command = RefCell::new(SceCommandLoadScene::new("Q01".into(), "y".into()));
        let done = Cell::new(false);
        failures.set(0);
        let mut observed = 0;
        for _ in 0..600 {
            ui.update(1. / 30., |frame| {
                let mut vm = route.director.sce_vm_mut();
                done.set(command.borrow_mut().update(
                    route.manager.clone(), frame, vm.state_mut(), 1. / 30.,
                ));
            });
            if failures.get() != observed {
                observed = failures.get();
                assert!(!done.get());
                let scene = route.manager.scn_scene().unwrap();
                assert_eq!(scene.inner::<ScnScene>().sub_name(), "yn10a");
                let vm = route.director.sce_vm();
                let state = vm.global_state().persistent_state();
                assert_eq!(state.sub_scene_name().as_deref(), Some("yn10a"));
                assert_eq!(state.money(), 281);
            }
            if done.get() { break; }
        }
        assert_eq!(observed, 2);
        assert!(done.get());
        assert_eq!(route.manager.scn_scene().unwrap().inner::<ScnScene>().sub_name(), "y");
        let vm = route.director.sce_vm();
        let state = vm.global_state().persistent_state();
        assert_eq!(state.sub_scene_name().as_deref(), Some("y"));
        assert_eq!(state.money(), 281);
        assert!(state.mechanism_states("Q01", "yn10a").is_some());
        let disk = PersistentState::try_load(slot.app(), 1).unwrap();
        assert_eq!(disk.sub_scene_name().as_deref(), Some("yn10a"));
    });
}
