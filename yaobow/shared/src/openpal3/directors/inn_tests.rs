//! Walk to the Xiaoyao Inn desk and talk through the normal field button.
use super::*;

fn confirm(route: &Route) {
    route.input.borrow().tap(Key::GamePadEast);
    route.tick(1. / 30.);
    route.input.borrow().end_frame();
    route.tick(1. / 30.);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_xiaoyao_inn_uses_the_active_keeper_and_returns_control() {
    with_scene_assets(|assets, ui| {
        for (block, story, keeper, entry, chat) in [
            ("xn01", 10600, 12, 1415, 1416),
            ("xn01", 121200, 11, 1801, 1802),
            ("xn01a", 10600, 13, 1415, 1416),
        ] {
            let slot = TestSlot::new();
            let mut seed = PersistentState::new("OpenPAL3".into());
            seed.set_global(i16::MIN, story);
            seed.add_money(100);
            let street = block == "xn01" && story == 10600;
            if street {
                seed.set_scene_name("Q01".into(), "x".into());
                seed.set_position(Vec3::new(196., 0., -299.));
            } else {
                seed.set_scene_name("Q01".into(), block.into());
                seed.set_position(Vec3::new(-5., -0.4, 130.));
            }
            seed.set_nav_layer(0);
            seed.save_to_path(&slot.0.join("Save/1.json")).unwrap();
            let calls = Entrances::default();
            let load = || {
                Route::load_with_audio(
                    slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
                )
            };
            let route = load();
            if street {
                route.walk((236, 45));
                assert!(calls.0.borrow().contains(&207));
            }
            let component = route.manager.scn_scene().unwrap();
            let scene = component.inner::<ScnScene>();
            assert_eq!(scene.sub_name(), block);
            let npc = scene.get_role_entity(keeper).unwrap();
            assert!(npc.visible());
            if block == "xn01" {
                let inactive = if keeper == 12 { 11 } else { 12 };
                assert!(!scene.get_role_entity(inactive).unwrap().visible());
            }
            let target = npc.transform().borrow().position();
            route.walk((28, 19));
            let stand = route.director.controlled_role_position().unwrap();
            let distance = Vec3::sub(&stand, &target).norm();
            eprintln!("{block} story {story}, distance {distance}, {entry} -> {chat}");
            assert!(distance > 100.);
            assert_eq!(scene.test_role_trigger(&stand, keeper), None);
            let player = scene.get_role_entity(0).unwrap();
            scene.set_mechanism_player(Some((player.clone(), 1)));
            assert_eq!(scene.test_role_trigger(&stand, 0), None);
            scene.set_mechanism_player(Some((player, 0)));
            let probe = |x, z| scene.test_role_trigger(&scene.nav_coord_to_scene_coord(0, x, z), 0);
            assert_ne!(probe(18.5, 10.5), Some(entry)); // across the side wall
            assert_ne!(probe(28.5, 23.5), Some(entry)); // too far away
            if block == "xn01" {
                assert_eq!(probe(31.5, 19.5), Some(1261)); // nearer guest
            }
            for row in [19, 21] {
                if row != 19 {
                    route.walk((28, row));
                }
                calls.0.borrow_mut().clear();
                confirm(&route);
                assert_eq!(&*calls.0.borrow(), &[entry]);
                route.tick(1. / 30.);
                confirm(&route);
                assert_eq!(&*calls.0.borrow(), &[entry, chat]);
                let vm = route.director.sce_vm();
                assert!(vm.is_busy());
                assert_eq!(vm.state().context().current_proc_id(), Some(chat));
                // The wait must be on a real Dlg in the selected procedure.
                let (pc, waits, _) = vm.script_progress();
                assert_eq!(waits, 1);
                assert!(matches!(
                    (chat, pc),
                    (1416, Some(169 | 278)) | (1802, Some(3713))
                ));
                drop(vm);
                confirm(&route);
                route.settle();
                assert_eq!(&*calls.0.borrow(), &[entry, chat]);
            }
            {
                let vm = route.director.sce_vm();
                assert!(vm.global_state().adv_input_enabled());
                let saved = vm.global_state().persistent_state();
                assert_eq!(saved.money(), 100);
                assert_eq!(saved.get_global(i16::MIN), Some(story));
            }
            if block == "xn01" {
                // At the middle of the counter the guest to the right is
                // actually closer. Face the counter, then turn to the guest.
                route.walk((29, 19));
                let selected = || {
                    let here = route.director.controlled_role_position().unwrap();
                    scene.test_role_trigger(&here, 0)
                };
                assert_eq!(selected(), Some(entry));
                route.step_toward(1., 0., 1.);
                assert_eq!(selected(), Some(1261));
                route.walk((28, 21));
            }
            if street {
                // Emulate a Beta 63 indoor slot with both keepers visible.
                let other = scene.get_role_entity(11).unwrap();
                RoleController::get_role_controller(other)
                    .unwrap()
                    .inner::<RoleController>()
                    .set_active(true);
                route.save();
                let restored = load();
                let component = restored.manager.scn_scene().unwrap();
                let scene = component.inner::<ScnScene>();
                assert!(!scene.get_role_entity(11).unwrap().visible());
                calls.0.borrow_mut().clear();
                confirm(&restored);
                assert_eq!(&*calls.0.borrow(), &[entry]);
                restored.tick(1. / 30.);
                confirm(&restored);
                assert_eq!(&*calls.0.borrow(), &[entry, chat]);
                confirm(&restored);
                restored.settle();
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_xiaoyao_inn_li_lan_story_respects_both_glove_choices() {
    with_scene_assets(|assets, ui| {
        for give in [false, true] {
            let slot = TestSlot::new();
            let mut seed = PersistentState::new("OpenPAL3".into());
            seed.set_scene_name("Q01".into(), "xn01".into());
            seed.set_position(Vec3::new(84., -0.4, -8.));
            seed.set_global(i16::MIN, 121200);
            seed.set_global(-32763, 0);
            assert!(seed.grant_world_item(8130, &assets.stats_data()));
            seed.save_to_path(&slot.0.join("Save/1.json")).unwrap();
            let calls = Entrances::default();
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
            );
            calls.0.borrow_mut().clear();
            confirm(&route);
            assert_eq!(&*calls.0.borrow(), &[1801]);
            route.tick(1. / 30.);
            confirm(&route);
            assert_eq!(&*calls.0.borrow(), &[1801, 1802]);
            let mut chose = false;
            for tick in 0..1800 {
                if !route.director.sce_vm().is_busy() {
                    break;
                }
                // Q01/1802 DlgTime at 1291. Wait for release before choosing
                // silence (first row) or taking out the gloves (second row).
                let (pc, waits, _) = route.director.sce_vm().script_progress();
                if !chose && pc == Some(1314) && waits == 1 {
                    route.tick(1. / 30.);
                    if give {
                        route.input.borrow().tap(Key::GamePadDPadDown);
                        route.tick(1. / 30.);
                        route.input.borrow().end_frame();
                    }
                    confirm(&route);
                    chose = true;
                } else if tick % 6 == 0 {
                    confirm(&route);
                } else {
                    route.tick(1. / 30.);
                }
            }
            route.settle();
            let vm = route.director.sce_vm();
            let saved = vm.global_state().persistent_state();
            assert!(chose);
            assert_eq!(saved.get_global(-32763), Some(if give { 2 } else { 1 }));
            assert_eq!(saved.inventory().contains(8130), !give);
            assert_eq!(saved.get_global(i16::MIN), Some(121200));
            assert_eq!(&*calls.0.borrow(), &[1801, 1802]);
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_inn_payment_is_once_and_ordered() {
    with_scene_assets(|assets, ui| {
        let yuzhou = Vec3::new(84., -0.4, -8.);
        let fengdu = Vec3::new(38., 0., -166.);
        for (scene, room, pos, story, after, entry, welcome, refused, goodbye) in [
            ("Q01", "xn01", yuzhou, 10600, 10600, 1415, 1418, 1419, 1420),
            ("Q01", "xn01a", yuzhou, 11101, 11200, 1415, 1418, 1419, 1420),
            ("Q01", "xn01", yuzhou, 121200, 121200, 1801, 1421, 1422, 1423),
            ("Q13", "n06", fengdu, 120301, 120302, 1407, 1411, 1412, 1413),
        ] {
            let slot = TestSlot::new();
            let mut seed = PersistentState::new(slot.app().into());
            seed.set_scene_name(scene.into(), room.into());
            seed.set_position(pos);
            seed.set_global(i16::MIN, story);
            seed.add_money(49);
            seed.party_mut().set_in_team(1, true);
            let data = assets.stats_data();
            for id in 0..3 {
                for (key, value) in [(0, 3), (1, 2), (2, 1)] {
                    seed.stats_mut().set_script_resource(id, key, value);
                }
            }
            seed.try_save(1).unwrap();
            let calls = Entrances::default();
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
            );
            let tick = || {
                route.tick(1. / 30.);
                route.input.borrow().end_frame();
            };
            let key = |key| {
                route.input.borrow().tap(key);
                tick();
                tick();
            };
            let saved = || route.director.sce_vm().global_state().persistent_state().clone();
            let before = saved();
            let open = || {
                calls.0.borrow_mut().clear();
                route.input.borrow().press_down(Key::GamePadEast);
                for _ in 0..5 { tick(); }
                route.input.borrow().release(Key::GamePadEast);
                tick();
                tick();
                assert_eq!(&*calls.0.borrow(), &[entry]);
                assert!(route.director.sce_vm().is_busy());
                assert!(!route.director.sce_vm().global_state().adv_input_enabled());
            };
            let offer = || {
                open();
                key(Key::GamePadDPadDown);
                route.input.borrow().press_down(Key::GamePadEast);
                for _ in 0..6 { tick(); }
                route.input.borrow().release(Key::GamePadEast);
                tick();
                tick();
                assert_eq!(&*calls.0.borrow(), &[entry]);
                assert!(route.director.sce_vm().is_busy());
            };
            offer();
            key(Key::GamePadSouth);
            assert!(route.director.sce_vm().is_busy());
            key(Key::GamePadSouth);
            route.settle();
            assert_eq!(&*calls.0.borrow(), &[entry]);
            open();
            key(Key::GamePadDPadUp);
            key(Key::GamePadEast);
            route.settle();
            assert_eq!(&*calls.0.borrow(), &[entry]);
            assert_eq!(saved().money(), 49);
            assert_eq!(saved().get_global(i16::MIN), Some(story));

            offer();
            key(Key::GamePadEast);
            assert_eq!(&*calls.0.borrow(), &[entry, refused]);
            key(Key::GamePadEast);
            route.settle();
            assert_eq!(saved().money(), 49);
            assert_eq!(saved().get_global(i16::MIN), Some(story));
            assert_eq!(saved().battle_fields(), before.battle_fields());
            route.director.sce_vm_mut().state_mut().global_state_mut().persistent_state_mut()
                .add_money(1);

            offer();
            assert_eq!(saved().money(), 50);
            route.input.borrow().press_down(Key::GamePadEast);
            for _ in 0..6 { tick(); }
            route.input.borrow().release(Key::GamePadEast);
            tick();
            assert_eq!(saved().money(), 50);
            assert_eq!(&*calls.0.borrow(), &[entry, welcome]);
            assert_eq!(saved().get_global(i16::MIN), Some(story));
            assert_eq!(saved().stats().character(0).unwrap().current().hp, 3);
            key(Key::GamePadEast);
            for _ in 0..120 {
                tick();
                if route.director.sce_vm().state().curtain() == 1. { break; }
            }
            assert_eq!(route.director.sce_vm().state().curtain(), 1.);
            tick(); // fade-out ticket retired, black timer starts
            route.tick(1.);
            assert_eq!(saved().money(), 50);
            assert_eq!(saved().stats().character(0).unwrap().current().hp, 3);
            assert_eq!(&*calls.0.borrow(), &[entry, welcome]);
            route.tick(0.001);
            assert_eq!(route.director.sce_vm().state().curtain(), 1.);
            assert_eq!(saved().money(), 0);
            assert_eq!(saved().stats().character(0).unwrap().current().hp,
                before.stats().attributes(0, &data).unwrap().hp);
            assert_eq!(&*calls.0.borrow(), &[entry, welcome]);
            for _ in 0..120 {
                tick();
                if calls.0.borrow().last() == Some(&goodbye) { break; }
            }
            assert_eq!(route.director.sce_vm().state().curtain(), 0.);
            assert_eq!(&*calls.0.borrow(), &[entry, welcome, goodbye]);
            assert_eq!(saved().money(), 0);
            assert_eq!(saved().get_global(i16::MIN), Some(after));
            tick();
            key(Key::GamePadEast);
            route.settle();
            let result = saved();
            assert_eq!(result.money(), 0);
            assert_eq!(result.get_global(i16::MIN), Some(after));
            for id in [0, 1] {
                let now = result.stats().character(id).unwrap().current();
                let max = result.stats().attributes(id, &data).unwrap();
                assert_eq!((now.hp, now.qi, now.mp), (max.hp, 2, max.mp));
            }
            assert_eq!(result.stats().character(2).unwrap().current(),
                before.stats().character(2).unwrap().current());
            assert!(route.director.sce_vm().global_state().adv_input_enabled());
            result.try_save(1).unwrap();
            let restored = PersistentState::try_load(slot.app(), 1).unwrap();
            assert_eq!(restored.get_global(i16::MIN), Some(after));
            assert_eq!(restored.battle_fields(), result.battle_fields());
        }
    });
}
