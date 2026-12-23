//! Drive Q01 door 5 and its merchant using normal field input. Only InTeam is injected.
use super::*;

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_q01_pharmacy_purchase_and_party_survive_store_exit_and_reentry() {
    with_scene_assets(|assets, ui| {
        let mut seed = PersistentState::new("OpenPAL3".into());
        let data = assets.stats_data();
        seed.stats_mut().fill_all_resources(&data);
        seed.add_money(281);
        for id in [6306, 6205, 6227] {
            assert!(seed.grant_world_item(id, &data));
        }
        seed.set_global(i16::MIN, 10600);
        seed.add_favor(1, 5);
        seed.add_favor(5, 7);
        seed.set_sword_enabled(true);
        seed.set_handbook_enabled(false);
        let restored = q01_pharmacy(assets, ui, seed);
        assert_eq!(restored.money(), 201);
        assert_eq!(
            restored
                .inventory()
                .stacks()
                .iter()
                .map(|s| (s.id, s.count))
                .collect::<Vec<_>>(),
            [(6306, 1), (6205, 2), (6227, 1)]
        );
        assert_eq!(
            [0, 1, 2].map(|id| restored.party().formation_slot(id)),
            [Some(3), Some(2), Some(1)]
        );
    });
}

fn q01_pharmacy(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    mut expected: PersistentState,
) -> PersistentState {
    use crate::scripting::sce::{SceCommand, commands::SceCommandInTeam};
    #[derive(Clone, Default)]
    struct Stops(Rc<RefCell<Vec<u32>>>);
    impl SceProcHooks for Stops {
        fn proc_begin(&self, _: &str, _: u32, _: &mut GlobalState) {}
        fn proc_end(&self, _: &str, id: u32, _: &mut GlobalState) {
            if matches!(id, 171 | 172 | 1401) {
                self.0.borrow_mut().push(id);
            }
        }
    }
    let slot = TestSlot::new();
    let stops = Stops::default();
    // Start in the middle of the exit cell (278, 183) outside door 5.
    expected.set_scene_name("Q01".into(), "b".into());
    expected.set_position(Vec3::new(987.5696, 102.27673, -90.6914));
    expected.set_nav_layer(0);
    expected.save_to_path(&slot.0.join("Save/1.json")).unwrap();
    let load = || {
        Route::load_with_audio(
            slot.app(),
            assets,
            ui,
            "wg005",
            Default::default(),
            stops.clone(),
        )
    };
    let check = |route: &Route, expected: &PersistentState, block: &str| {
        let vm = route.director.sce_vm();
        let state = vm.global_state().persistent_state();
        assert_eq!(state.battle_fields(), expected.battle_fields());
        assert_eq!(state.sub_scene_name().as_deref(), Some(block));
        assert_eq!(state.role_controlled(), expected.role_controlled());
        assert_eq!(state.favor(5), expected.favor(5));
        assert_eq!(state.sword_enabled(), expected.sword_enabled());
        assert_eq!(state.handbook_enabled(), expected.handbook_enabled());
        assert_eq!(state.get_global(i16::MIN), expected.get_global(i16::MIN));
        for id in 0..5 {
            assert_eq!(
                state.party().formation_slot(id),
                expected.party().formation_slot(id)
            );
            assert_eq!(
                state.party().formation_flags(id),
                expected.party().formation_flags(id)
            );
        }
    };
    let team = |route: &Route, expected: &mut PersistentState, role, enabled: bool| {
        ui.update(1. / 30., |frame| {
            assert!(SceCommandInTeam::new(role, i32::from(enabled)).update(
                route.manager.clone(),
                frame,
                route.director.sce_vm_mut().state_mut(),
                0.
            ));
        });
        assert!(expected.party_mut().set_in_team(role, enabled));
    };
    let reload = |route: Route| {
        assert!(route.director.can_save_here());
        let pos = route.director.controlled_role_position().unwrap();
        let angle = heading(&route);
        route
            .director
            .sce_vm()
            .global_state()
            .persistent_state()
            .try_save(1)
            .unwrap();
        drop(route);
        let restored = load();
        check_heading(&restored, angle);
        assert!(
            Vec3::sub(&pos, &restored.director.controlled_role_position().unwrap()).norm() < 0.001
        );
        restored
    };
    // The counter and both doors are on straight paths. Keep the scripted
    // Z coordinate and use the stick to walk in world X at 30 Hz.
    let walk_x = |route: &Route, goal: f32| {
        assert!(!route.director.sce_vm().global_state().pass_through_wall());
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        for _ in 0..90 {
            let pos = route.director.controlled_role_position().unwrap();
            let (x, _) = scene.scene_coord_to_nav_coord(0, &pos);
            if (goal - x).abs() < 0.3 || route.director.sce_vm().is_busy() {
                break;
            }
            let m = *route.manager.scene().unwrap().camera().transform().matrix();
            let scale = (goal - x).signum() / m[2][2].abs().max(m[2][0].abs());
            route
                .input
                .borrow()
                .set_axis(Axis::LeftStickX, m[2][2] * scale);
            route
                .input
                .borrow()
                .set_axis(Axis::LeftStickY, m[2][0] * scale);
            route.tick(1. / 30.);
            route.input.borrow().clear_axis(Axis::LeftStickX);
            route.input.borrow().clear_axis(Axis::LeftStickY);
        }
        drop(component);
        route.settle();
    };
    let shop = |route: &Route, buy: bool| {
        let tap = |key| {
            route.input.borrow().tap(key);
            route.tick(1. / 30.);
            route.input.borrow().end_frame();
        };
        walk_x(route, 18.5);
        tap(Key::F);
        for _ in 0..4 {
            route.tick(1. / 30.);
        }
        assert!(route.director.sce_vm().is_busy());
        assert!(!route.director.can_save_here());
        if buy {
            tap(Key::GamePadDPadDown);
            tap(Key::GamePadEast);
        }
        tap(Key::GamePadSouth);
        route.settle();
    };

    let route = load();
    check(&route, &expected, "b");
    team(&route, &mut expected, 1, true);
    walk_x(&route, 281.);
    check(&route, &expected, "bn03");
    shop(&route, false);
    check(&route, &expected, "bn03");
    shop(&route, true);
    let previous = expected.inventory().quantity(6205);
    let money = expected.money();
    assert_eq!(assets.stats_data().item(6205).unwrap().price, 80);
    assert!(expected.trade_shop_item(6205, 80, 1, true));
    assert_eq!(
        (expected.money(), expected.inventory().quantity(6205)),
        (money - 80, previous + 1)
    );
    check(&route, &expected, "bn03");
    for _ in 0..2 {
        team(&route, &mut expected, 1, false);
    }
    let route = reload(route);
    check(&route, &expected, "bn03");
    team(&route, &mut expected, 2, true);
    walk_x(&route, 3.);
    check(&route, &expected, "b");
    for _ in 0..2 {
        team(&route, &mut expected, 1, true);
    }
    let route = reload(route);
    check(&route, &expected, "b");
    assert_ne!(
        expected.party().formation_slot(1),
        expected.party().formation_slot(2)
    );
    walk_x(&route, 281.);
    shop(&route, false);
    check(&route, &expected, "bn03");
    walk_x(&route, 3.);
    let route = reload(route);
    check(&route, &expected, "b");
    assert_eq!(*stops.0.borrow(), [171, 1401, 1401, 172, 171, 1401, 172]);
    PersistentState::try_load(slot.app(), 1).unwrap()
}
