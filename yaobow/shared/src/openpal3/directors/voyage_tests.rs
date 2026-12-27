use super::*;
use mini_fs::StoreExt;

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_rowing_hands_the_quay_camera_to_the_dialogue() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let mut j = checkpoint(
            assets,
            ui,
            dir.to_str().unwrap(),
            ("Q17", "q17", 20701, (7, 10)),
            |seed| {
                for role in [1, 3, 4] {
                    seed.party_mut().set_in_team(role, true);
                }
                seed.skip_field_battles = true;
            },
        );
        let r = &j.route;
        r.director.sce_vm_mut().call_proc(1004);
        let mut sections = std::collections::BTreeMap::new();
        let mut observed = 0;
        let mut steering = false;
        for tick in 0..9000 {
            let root = r.manager.scene().unwrap();
            let mut confirm = tick % 4 == 1 && !r.director.is_loading();
            if let Some(hull) = root.find_named("ROW_BOAT", false) {
                let c = r.manager.scn_scene().unwrap();
                let s = c.inner::<ScnScene>();
                let n = sections.entry(s.sub_name().to_owned()).or_insert(0);
                *n += 1;
                let pos = hull.transform().borrow().position();
                assert!(hull.visible() && hull.get_rendering_component().is_some());
                assert!(!r.director.sce_vm().global_state().adv_input_enabled());
                // The staged loader retains the finished map for its
                // first progress frame before popping its entities.
                if r.director.is_loading() {
                    let end = if s.sub_name() == "1" { 618. } else { 45. };
                    assert!((s.scene_coord_to_nav_coord(0, &pos).1 - end).abs() < 0.01);
                }
                if *n < 30 {
                    confirm = false;
                }
                if *n > 2 && s.sub_name() == "1" {
                    let (x, z) = s.scene_coord_to_nav_coord(0, &pos);
                    if *n < 30 {
                        assert!((z - 50.).abs() < 0.01);
                    }
                    if z < 160. && x > 32. {
                        r.input.borrow().set_axis(Axis::LeftStickX, 1.);
                    } else {
                        r.input.borrow().clear_axis(Axis::LeftStickX);
                    }
                    if z > 65. && z < 100. && x < 40. {
                        steering = true;
                    }
                }
            }
            if confirm {
                r.input.borrow().tap(Key::GamePadEast);
            }
            r.tick(DT);
            r.input.borrow().end_frame();
            let vm = r.director.sce_vm();
            let ctx = vm.state().context();
            if ctx.sce_name().eq_ignore_ascii_case("q03")
                && ctx.current_proc_id() == Some(1001)
                && matches!(
                    vm.script_progress().0,
                    Some(256 | 264 | 384 | 392 | 672 | 680 | 842 | 850 | 922 | 930)
                )
            {
                assert!(!vm.script_progress().2);
                let eye = r.manager.scene().unwrap().camera().transform().position();
                assert!(
                    Vec3::sub(&eye, &Vec3::new(1863.14, 285.64, 152.53)).norm() < 0.01,
                    "{eye:?}"
                );
                if observed == 0 {
                    let mut cast = vec![];
                    for id in [0, 1, 3, 4] {
                        let e = r.manager.get_resolved_role(vm.state(), id).unwrap();
                        assert!(e.visible());
                        let pos = e.transform().borrow().position();
                        assert!(cast.iter().all(|other| Vec3::sub(&pos, other).norm() > 40.));
                        cast.push(pos);
                    }
                }
                observed += 1;
            }
            if !vm.is_busy() && j.stage() == 20901 {
                break;
            }
        }
        assert!(observed > 0 && steering);
        assert_eq!(sections.len(), 2);
        assert!(sections.values().all(|&n| n > 750));
        assert_eq!(j.stage(), 20901);
        assert!(!j.route.director.sce_vm().is_busy());
        step(&mut j, "e1002 !21000 e1002 e1602 !21300 @M06/1");
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_zhenjiang_vendor_escort_lesson_and_old_slot() {
    use radiance::rendering::Pal3ActorMaterialDef;
    with_scene_assets(|assets, ui| {
        for (skin, solid) in [("239", true), ("278", false)] {
            let path = format!("/basedata/basedata/ROLE/{skin}/{skin}.tga");
            let definition =
                Pal3ActorMaterialDef::create(&path, |file| assets.vfs().open(file).ok());
            definition.textures()[0].with_image(|image| {
                let image = image.unwrap();
                assert_eq!(image.pixels().all(|p| p.0[3] == 255), solid);
                assert!(image.pixels().any(|p| p.0[0] > 80 && p.0[3] == 255));
            });
        }
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let app = dir.to_str().unwrap();
        let mut j = checkpoint(assets, ui, app, ("Q03", "q03", 21000, (101, 89)), |seed| {
            seed.party_mut().set_in_team(1, true);
        });
        let vendor = j
            .route
            .manager
            .scn_scene()
            .unwrap()
            .inner::<ScnScene>()
            .get_role_entity(40)
            .unwrap();
        assert!(vendor.visible() && vendor.get_rendering_component().is_some());
        step(&mut j, "t1260 e441 @Q03/n03");
        let data = assets.stats_data();
        assert_eq!(data.formula(6223), Some(&[6214, 6215][..]));
        assert_eq!(data.formula(6204), Some(&[6203, 6203][..]));
        assert_eq!(data.formula(6230), Some(&[6216, 6219, 6224][..]));
        {
            let mut vm = j.route.director.sce_vm_mut();
            let mut st = vm.global_state_mut().persistent_state_mut();
            assert_eq!(st.get_global(-32758), Some(1));
            assert_eq!(st.formulas[&6223].learner, 0);
            assert!(!st.learn_formula(6223, 1));
            // Simulate a Beta 70 save at the same point.
            st.formulas.clear();
        }
        j.route.director.sce_vm_mut().recover_escort_lesson();
        j.route.tick(DT);
        j.press(Key::GamePadDPadDown);
        j.press(Key::GamePadEast);
        j.advance();
        let file = dir.join("Save/4.json");
        {
            let mut vm = j.route.director.sce_vm_mut();
            let mut st = vm.global_state_mut().persistent_state_mut();
            assert_eq!(st.formulas[&6223].learner, 1);
            st.grant_world_item(6214, &data);
            let mut rng = crate::openpal3::combat::CombatRng::new(333);
            assert_eq!(st.compound(&data, 6223, &mut rng), -3);
            assert_eq!(rng.draws(), 0);
            assert_eq!(st.inventory().quantity(6214), 1);
            for (seed, result) in [(333, 0), (0, 1)] {
                let mut rng = crate::openpal3::combat::CombatRng::new(seed);
                st.grant_world_item(6215, &data);
                assert_eq!(st.compound(&data, 6223, &mut rng), result);
                assert_eq!(rng.draws(), 1);
                assert_eq!(st.inventory().quantity(6215), 0);
                assert_eq!(st.inventory().quantity(6214), 0);
                st.grant_world_item(6214, &data);
            }
            st.save_to_path(&file).unwrap();
        }
        let saved = PersistentState::load_from_path(app, &file).unwrap();
        assert_eq!(saved.formulas[&6223].learner, 1);
        assert_eq!(saved.formulas[&6223].practice, 2);
        assert_eq!(saved.inventory().quantity(6223), 1);
        j.route.director.sce_vm_mut().recover_escort_lesson();
        assert!(!j.route.director.sce_vm().is_busy());
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_formula_catalog_menu_and_transactions() {
    use crate::openpal3::{combat::CombatRng, menu_state::Pal3MenuState};
    let data = crate::openpal3::ui_art::fixture::shipped().stats_data();
    let state = std::rc::Rc::new(std::cell::RefCell::new(PersistentState::new(PAL3_APP_NAME.into())));
    let ui = Pal3MenuState::create(state.clone(), Some(data.clone()));
    assert_eq!(ui.formula_item(0), 0);
    state.borrow_mut().party_mut().set_in_team(1, true);
    for (row, (product, parts)) in [
        (6202, &[6201, 6201][..]), (6204, &[6203, 6203]), (6210, &[6204, 6208]),
        (6206, &[6205, 6205]), (6223, &[6214, 6215]), (6230, &[6216, 6219, 6224]),
        (6224, &[6217, 6218]), (6208, &[6206, 6206, 6206]),
    ].into_iter().enumerate() {
        let learner = (row % 2) as i32;
        let id = product as i32;
        assert_eq!(data.formula(product), Some(parts));
        assert!(state.borrow_mut().learn_formula(product, learner));
        assert_eq!(ui.formula_item(row as i32), id);
        assert_eq!(ui.formula_learner(id), learner);
        assert_eq!(ui.formula_practice(id), 0);
        for (j, &part) in parts.iter().enumerate() {
            assert_eq!(ui.formula_ingredient(id, j as i32), part as i32);
        }
    }
    assert_eq!(ui.formula_item(8), 0);
    assert_eq!(ui.formula_chance(6208), 6);
    for (seed, expected) in [(634, 1), (7, 0)] {
        let mut st = state.borrow_mut();
        let mut rng = CombatRng::new(seed); // low ten bits 60 and 61
        st.formulas.get_mut(&6208).unwrap().practice = 0;
        st.inventory_mut().add_stack(6206, 2);
        assert_eq!(st.compound(&data, 6208, &mut rng), -3);
        st.inventory_mut().add_stack(6206, 1);
        st.party_mut().set_in_team(1, false);
        assert_eq!(st.compound(&data, 6208, &mut rng), -1);
        st.party_mut().set_in_team(1, true);
        assert_eq!(st.inventory().quantity(6206), 3);
        assert_eq!(st.formulas[&6208].practice, 0);
        assert_eq!(rng.draws(), 0);
        assert_eq!(st.compound(&data, 6208, &mut rng), expected);
        assert_eq!(st.inventory().quantity(6206), 0);
        assert_eq!(st.formulas[&6208].practice, 1);
        assert_eq!(rng.draws(), 1);
    }
    assert_eq!(ui.bag_quantity(6208), 1);
    let mut st = state.borrow_mut();
    let mut rng = CombatRng::new(1556); // 1023, even a guaranteed result draws once
    st.inventory_mut().add_stack(6216, 1);
    st.inventory_mut().add_stack(6219, 1);
    assert_eq!(st.compound(&data, 6230, &mut rng), -3);
    st.inventory_mut().add_stack(6224, 1);
    st.inventory_mut().add_stack(6230, 99);
    assert_eq!(st.compound(&data, 6230, &mut rng), -2);
    assert_eq!(rng.draws(), 0);
    st.inventory_mut().remove_one(6230);
    assert_eq!(st.compound(&data, 6230, &mut rng), 1);
    assert_eq!(rng.draws(), 1);
    assert_eq!(st.inventory().quantity(6230), 99);
    assert!([6216,6219,6224].into_iter().all(|id| !st.inventory().contains(id)));
}
