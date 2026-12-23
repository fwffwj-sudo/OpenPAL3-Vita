//! Save on the transition tick. An extra frame would mask stale snapshots.
use super::*;
use crate::scripting::sce::{SceCommand, commands::SceCommandRoleSetLayer};

struct NoHooks;
impl SceProcHooks for NoHooks {
    fn proc_begin(&self, _: &str, _: u32, _: &mut GlobalState) {}
    fn proc_end(&self, _: &str, _: u32, _: &mut GlobalState) {}
}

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
        let from = scene.nav_coord_to_scene_coord(0, 39.5, 96.5);
        let to = scene.nav_coord_to_scene_coord(0, 39.5, 95.5);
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
        drop(component);
        drop(route);
        let route = load();
        check_layer(&route, slot.app(), 1);
        let restored = route.director.controlled_role_position().unwrap();
        assert_eq!(
            [restored.x, restored.y, restored.z],
            [landing.x, landing.y, landing.z]
        );
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_script_layer_only_tracks_the_controlled_role() {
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
        set(-1, 1);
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
fn shipped_ladder_saves_the_landing_even_without_a_layer_change() {
    with_scene_assets(|assets, ui| {
        for (map, block, x, z, expected_layer) in
            [("M02", "1", 230., 50., 0), ("M15", "a", 47., 46., 1)]
        {
            let slot = TestSlot::new();
            let mut seed = PersistentState::new(slot.app().into());
            seed.set_scene_name(map.into(), block.into());
            seed.stats_mut().fill_all_resources(&assets.stats_data());
            seed.try_save(1).unwrap();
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
            let from = scene.nav_coord_to_scene_coord(0, x + 0.5, z + 0.5);
            let Some(LadderTestResult::NewPosition((_, landing))) = scene.test_ladder(0, &from)
            else {
                panic!("missing ladder in {map}/{block}");
            };
            assert!(route.director.teleport_controlled_role(from));
            route.input.borrow().tap(Key::F);
            route.tick(1. / 30.);
            route.input.borrow().end_frame();
            let pos = route.director.controlled_role_position().unwrap();
            assert_eq!(
                [pos.x, pos.y, pos.z],
                [landing.x, landing.y, landing.z],
                "{map}/{block}"
            );
            check_layer(&route, slot.app(), expected_layer);
        }
    });
}
