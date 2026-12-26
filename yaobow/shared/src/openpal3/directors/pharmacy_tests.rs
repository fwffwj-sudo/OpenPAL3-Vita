//! Visit two pharmacies using normal field input. Only InTeam is injected.
use super::*;

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_q01_pharmacy_purchase_and_party_survive_store_exit_and_reentry() {
    with_scene_assets(|assets, ui| {
        let mut seed = PersistentState::new("OpenPAL3".into());
        let data = assets.stats_data();
        seed.stats_mut().fill_all_resources(&data);
        // The shop sells medicine. Neither buying it nor leaving and
        // rejoining the party should cure the absent member.
        assert!(seed.stats_mut().set_poison(1, 0, 6));
        assert!(seed.stats_mut().set_poison(1, 2, 8));
        seed.add_money(281);
        for id in [6306, 6205, 6227] {
            assert!(seed.grant_world_item(id, &data));
        }
        seed.set_global(i16::MIN, 10600);
        seed.add_favor(1, 5);
        seed.add_favor(5, 7);
        seed.set_sword_enabled(true);
        seed.set_handbook_enabled(false);
        let slot = TestSlot::new();
        let restored = visit_pharmacy(assets, ui, seed, &Q01, &slot);
        assert_eq!(
            restored.stats().character(1).unwrap().poisons(),
            &[6, 0, 8, 0, 0]
        );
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
        // Reposition the same slot at the M23 entrance. Both reloads now
        // start from western plates, with the exit active on the last trip.
        super::m23_tests::run_route(assets, ui, [2, 4, 1, 3], true, restored);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_q07_pharmacy_reloads_both_paid_and_insufficient_funds_visits() {
    with_scene_assets(|assets, ui| {
        for (money, balance, count) in [(281, 1, 2), (272, 272, 1)] {
            let mut seed = PersistentState::new("OpenPAL3".into());
            let data = assets.stats_data();
            seed.stats_mut().fill_all_resources(&data);
            seed.add_money(money);
            for id in [6306, 6202, 6227] {
                assert!(seed.grant_world_item(id, &data));
            }
            seed.set_global(i16::MIN, 40500);
            let restored = visit_pharmacy(assets, ui, seed, &Q07, &TestSlot::new());
            assert_eq!(restored.money(), balance);
            assert_eq!(
                restored
                    .inventory()
                    .stacks()
                    .iter()
                    .map(|s| (s.id, s.count))
                    .collect::<Vec<_>>(),
                [(6306, 1), (6202, count), (6227, 1)]
            );
        }
    });
}

struct Pharmacy {
    map: &'static str,
    street: &'static str,
    room: &'static str,
    start: [f32; 3],
    enter_x: f32,
    counter_x: f32,
    exit_x: f32,
    enter: u32,
    exit: u32,
    row: usize,
    item: u32,
    price: i32,
}

// Start in the middle of the street cell used by each exit script.
const Q01: Pharmacy = Pharmacy {
    map: "Q01",
    street: "b",
    room: "bn03",
    start: [987.5696, 102.27673, -90.6914], // NAV (278, 183)
    enter_x: 281.,
    counter_x: 18.5,
    exit_x: 3.,
    enter: 171,
    exit: 172,
    row: 1,
    item: 6205,
    price: 80,
};
const Q07: Pharmacy = Pharmacy {
    map: "Q07",
    street: "q07",
    room: "n09",
    start: [-866.64905, -83.97195, 275.823], // NAV (75, 138)
    enter_x: 72.,
    // One cell farther east the other customer (1209) is closer.
    counter_x: 11.5,
    exit_x: 22.,
    enter: 675,
    exit: 676,
    row: 0,
    item: 6202,
    price: 280,
};

fn visit_pharmacy(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    mut expected: PersistentState,
    route_data: &Pharmacy,
    slot: &TestSlot,
) -> PersistentState {
    use crate::scripting::sce::{SceCommand, commands::SceCommandInTeam};
    #[derive(Clone, Default)]
    struct Stops(Rc<RefCell<Vec<u32>>>);
    impl SceProcHooks for Stops {
        fn proc_begin(&self, _: &str, _: u32, _: &mut GlobalState) {}
        fn proc_end(&self, _: &str, id: u32, _: &mut GlobalState) {
            if matches!(id, 171 | 172 | 675 | 676 | 1401) {
                self.0.borrow_mut().push(id);
            }
        }
    }
    let stops = Stops::default();
    let Pharmacy {
        map,
        street,
        room,
        start: [x, y, z],
        enter_x,
        counter_x,
        exit_x,
        enter,
        exit,
        row,
        item,
        price,
    } = *route_data;
    expected.set_scene_name(map.into(), street.into());
    expected.set_position(Vec3::new(x, y, z));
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
        let pos = route.director.controlled_role_position().unwrap();
        let angle = heading(&route);
        route.save();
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
    let affordable = expected.money() >= price;
    let shop = |route: &Route, buy: bool| {
        let tap = |key| {
            route.input.borrow().tap(key);
            route.tick(1. / 30.);
            route.input.borrow().end_frame();
        };
        walk_x(route, counter_x);
        tap(Key::F);
        for _ in 0..4 {
            route.tick(1. / 30.);
        }
        assert_eq!(
            route.director.sce_vm().state().context().current_proc_id(),
            Some(1401)
        );
        assert!(!route.director.can_save_here());
        if buy {
            for _ in 0..row {
                tap(Key::GamePadDPadDown);
            }
            tap(Key::GamePadEast); // Review the basket.
            tap(Key::GamePadEast); // Confirm payment.
            if !affordable {
                tap(Key::GamePadSouth); // A rejected payment stays in review.
            }
        }
        tap(Key::GamePadSouth);
        route.settle();
    };

    let route = load();
    check(&route, &expected, street);
    team(&route, &mut expected, 1, true);
    walk_x(&route, enter_x);
    check(&route, &expected, room);
    shop(&route, false);
    check(&route, &expected, room);
    shop(&route, true);
    assert_eq!(assets.stats_data().item(item).unwrap().price, price);
    assert_eq!(expected.trade_shop_item(item, price, 1, true), affordable);
    check(&route, &expected, room);
    for _ in 0..2 {
        team(&route, &mut expected, 1, false);
    }
    let route = reload(route);
    check(&route, &expected, room);
    team(&route, &mut expected, 2, true);
    walk_x(&route, exit_x);
    check(&route, &expected, street);
    for _ in 0..2 {
        team(&route, &mut expected, 1, true);
    }
    let route = reload(route);
    check(&route, &expected, street);
    assert_ne!(
        expected.party().formation_slot(1),
        expected.party().formation_slot(2)
    );
    walk_x(&route, enter_x);
    shop(&route, false);
    check(&route, &expected, room);
    walk_x(&route, exit_x);
    let route = reload(route);
    check(&route, &expected, street);
    assert_eq!(
        *stops.0.borrow(),
        [enter, 1401, 1401, exit, enter, 1401, exit]
    );
    PersistentState::try_load(slot.app(), 1).unwrap()
}
