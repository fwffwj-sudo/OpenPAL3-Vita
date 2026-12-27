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
        let inventory = || {
            r.director.sce_vm().global_state().persistent_state().inventory().quantity(6232)
        };
        let before = inventory();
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
                    let (x, z) = s.nav().cell_at(0, &pos).unwrap();
                    let cell = s.rowing_map().unwrap().map[z as usize][x as usize];
                    let expected = if s.sub_name() == "1" { 3 } else { 5 };
                    assert_eq!((cell.distance_to_border >> 8) as u8, expected);
                }
                if s.sub_name() == "1" {
                    if *n < 30 {
                        confirm = false;
                        assert_eq!((pos.x, pos.z), (156., 528.));
                    }
                    // Steer towards chest 2 and countersteer before reaching it.
                    match *n {
                        40..=44 => r.input.borrow().set_axis(Axis::LeftStickX, 1.),
                        145..=149 => r.input.borrow().set_axis(Axis::LeftStickX, -1.),
                        _ => r.input.borrow().clear_axis(Axis::LeftStickX),
                    }
                    if (1300.0..1320.0).contains(&pos.z) && (pos.x + 202.).abs() < 8. {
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
        assert_eq!(inventory(), before + 1);
        assert_eq!(sections.len(), 2);
        assert!(sections.values().all(|&n| n > 750));
        assert_eq!(j.stage(), 20901);
        assert!(!j.route.director.sce_vm().is_busy());
        step(&mut j, "e1002 !21000 e1002");
        j.walk(Goal::Event(1602)).unwrap();
        let r = &j.route;
        let mut starts = Vec::new();
        let mut markers = Vec::new();
        let mut last_loading = false;
        let mut travel = Vec::new();
        let mut cabin = Vec::new();
        for tick in 0..12000 {
            let loading = r.director.is_loading();
            let root = r.manager.scene().unwrap();
            let mut key = Key::GamePadEast;
            if let Some(hull) = root.find_named("ROW_BOAT", false) {
                let c = r.manager.scn_scene().unwrap();
                let s = c.inner::<ScnScene>();
                let pos = hull.transform().borrow().position();
                let section = s.sub_name().parse::<usize>().unwrap();
                if !loading && pos.z == 528. && starts.last() != Some(&section) {
                    assert_eq!(pos.x, if starts.is_empty() { 156. } else { 80. });
                    starts.push(section);
                }
                if loading && !last_loading {
                    let (x, z) = s.nav().cell_at(0, &pos).unwrap();
                    let cell = s.rowing_map().unwrap().map[z as usize][x as usize];
                    markers.push((cell.distance_to_border >> 8) as u8);
                }
                // Sink twice on the second leg. Both retries must return
                // to the first map. The second uses assisted navigation.
                if matches!(starts.len(), 2 | 4) {
                    r.input.borrow().set_axis(Axis::LeftStickX, -1.);
                    if starts.len() == 4 {
                        key = Key::GamePadWest;
                    }
                } else {
                    r.input.borrow().clear_axis(Axis::LeftStickX);
                }
            }
            last_loading = loading;
            if !loading && tick % 4 == 1 {
                r.input.borrow().tap(key);
            }
            r.tick(DT);
            r.input.borrow().end_frame();
            let vm = r.director.sce_vm();
            match (vm.state().context().current_proc_id(), vm.script_progress().0) {
                (Some(1006), Some(136)) => {
                    cabin.push(root.camera().transform().position());
                }
                (Some(1601), Some(200)) => {
                    let eye = root.camera().transform().position();
                    assert!((eye.y - 719.83).abs() < 0.001 && (eye.z - 1526.59).abs() < 0.001, "{eye:?}");
                    travel.push(eye.x);
                }
                _ => {}
            }
            if !vm.is_busy() && j.stage() == 21300 {
                break;
            }
        }
        assert_eq!(starts, [1, 2, 1, 2, 1, 2, 3]);
        assert_eq!(markers.len(), 7);
        for i in [1, 3] {
            assert_eq!(markers[i - 1], 3);
            assert!(!matches!(markers[i], 3 | 5));
        }
        assert_eq!(&markers[4..], &[3, 3, 5]);
        assert!(r.director.sce_vm().global_state().adv_input_enabled());
        step(&mut j, "!21300 @M06/1");
        // Compare the two translations and the fixed-eye pan to script
        // samples taken with the PC camera waiter (Q17/1006 and M06).
        assert!((46..=48).contains(&cabin.len()));
        assert!(Vec3::sub(&cabin[0], &Vec3::new(278.08, 150.56, 371.86)).norm() < 0.002);
        assert!(Vec3::sub(&cabin[45], &Vec3::new(208.08, 150.56, 391.86)).norm() < 0.002);
        assert!(cabin.windows(2).all(|w| Vec3::sub(&w[0], &w[1]).norm() < 2.6));
        assert!((121..=123).contains(&travel.len()), "{travel:?}");
        for (frame, x) in [(0, -1065.99), (30, -1032.307), (60, -950.99), (90, -869.673), (120, -835.99)] {
            assert!((travel[frame] - x).abs() < 0.002);
        }
        let r = &j.route;
        j.walk(Goal::Event(1201)).unwrap();
        let mut pitch = Vec::new();
        for frame in 0..3000 {
            if frame % 4 == 1 {
                r.input.borrow().tap(Key::GamePadEast);
            }
            r.tick(DT);
            r.input.borrow().end_frame();
            let vm = r.director.sce_vm();
            if vm.script_progress().0 == Some(428) {
                let root = r.manager.scene().unwrap();
                let cam = root.camera();
                let eye = cam.transform().position();
                assert!(Vec3::sub(&eye, &Vec3::new(-114.42, 293.82, -405.08)).norm() < 0.001);
                pitch.push((-cam.transform().matrix()[1][2]).asin().to_degrees());
            }
            if !vm.is_busy() {
                break;
            }
        }
        assert!((61..=63).contains(&pitch.len()), "{pitch:?}");
        for (frame, angle) in [(0, -18.97), (30, -16.47), (60, -13.97)] {
            assert!((pitch[frame] - angle).abs() < 0.001);
        }
        j.advance();
        let r = &j.route;
        let root = r.manager.scene().unwrap();
        let cam = root.camera();
        let m = cam.transform().matrix();
        assert!(((-m[0][2]).atan2(m[2][2]) - 1.24).abs() < 0.0001);
        assert!(r.director.sce_vm().global_state().adv_input_enabled());
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_zhenjiang_departure_keeps_the_ship_in_frame() {
    with_scene_assets(|assets, ui| {
        for hz in [30, 60] {
            let slot = TestSlot::new();
            let dir = slot.0.join(PAL3_APP_NAME);
            let mut j = checkpoint(
                assets,
                ui,
                dir.to_str().unwrap(),
                ("Q03", "q03", 21000, (352, 211)),
                |seed| {
                    for id in [1, 3, 4] {
                        seed.party_mut().set_in_team(id, true);
                    }
                    seed.skip_field_battles = true;
                },
            );
            j.advance();
            j.walk(Goal::Event(1602)).unwrap();
            let r = &j.route;
            let mut orbit = 0;
            let mut last = None;
            let mut sailed = false;
            for tick in 0..hz * 180 {
                if tick % 4 == 1 && !r.director.is_loading() {
                    r.input.borrow().tap(Key::GamePadEast);
                }
                r.tick(1. / hz as f32);
                r.input.borrow().end_frame();
                let vm = r.director.sce_vm();
                let Some(root) = r.manager.scene() else {
                    continue;
                };
                if root.find_named("ROW_BOAT", false).is_some() {
                    assert_eq!(vm.scripted_camera(), None);
                    assert!(sailed && (hz * 4..=hz * 4 + 4).contains(&orbit));
                    break;
                }
                let pc = vm.script_progress().0;
                if vm.state().context().current_proc_id() != Some(1006)
                    || !matches!(pc, Some(4298 | 4318 | 4350 | 4362))
                {
                    continue;
                }
                let role = r.manager.get_resolved_role(vm.state(), -1).unwrap();
                let pivot = role.transform().borrow().position();
                let boat = root.find_named("OBJECT_59", false).unwrap();
                assert!(boat.visible() && !role.visible());
                let pos = boat.transform().borrow().position();
                let mut camera = root.camera_mut();
                camera.set_aspect(960. / 544.);
                let eye = camera.transform().position();
                assert!((Vec3::sub(&eye, &pivot).norm() - 1144.).abs() < 0.01);
                assert!(eye.y > pos.y);
                for [x, y, z, d] in camera.frustum().planes {
                    assert!(x * pos.x + y * pos.y + z * pos.z + d >= 0., "{eye:?} {pos:?}");
                }
                if let Some(prev) = last {
                    assert!(Vec3::sub(&eye, &prev).norm() * (hz as f32) < 850.);
                }
                last = Some(eye);
                if pc == Some(4318) {
                    orbit += 1;
                } else if pc == Some(4350) {
                    assert!(Vec3::sub(&eye, &Vec3::new(577.07, 438.97, 1593.94)).norm() < 0.03);
                    sailed |= pos.x > 1750.;
                }
            }
            assert!(r.manager.scene().unwrap().find_named("ROW_BOAT", false).is_some());
        }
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
        j.route.director.sce_vm_mut().recover_story_lessons();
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
        j.route.director.sce_vm_mut().recover_story_lessons();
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

const STORY_SKILLS: [(i32, u32); 7] = [
    (0, 4101), (0, 4103), (0, 4104), (0, 4106), (1, 4201), (2, 4305), (3, 4402),
];

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_lesson_scan_executes_all_grants_and_preserves_progress() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let app = dir.to_str().unwrap();
        let mut j = checkpoint(assets, ui, app, ("Q03", "q03", 21000, (101, 89)), |seed| {
            for role in 1..5 {
                seed.party_mut().set_in_team(role, true);
            }
        });
        j.advance();
        let menu = j.route.director.sce_vm().global_state().menu_state();
        for (role, id) in STORY_SKILLS {
            assert_eq!(menu.magic_level(role, id as i32), 0);
        }
        for pass in 0..2 {
            j.route.director.sce_vm_mut().queue_shipped_lessons();
            j.advance();
            assert_eq!(menu.formula_item(7), 6208);
            assert_eq!(menu.formula_item(8), 0);
            for (role, id) in STORY_SKILLS {
                assert_eq!(menu.magic_level(role, id as i32), 1);
                assert!((0..menu.magic_count(role, 0))
                    .any(|i| menu.magic_item(role, 0, i) == id as i32));
                assert!(!menu.magic_name(id as i32).is_empty());
                assert_eq!(menu.magic_level((role+1)%5, id as i32), 0);
            }
            let mut vm = j.route.director.sce_vm_mut();
            let mut st = vm.global_state_mut().persistent_state_mut();
            assert_eq!(st.formulas.values().filter(|f| f.learner == 0).count(), 6);
            assert_eq!(st.formulas.values().filter(|f| f.learner == 1).count(), 2);
            if pass == 0 {
                for (role, id) in STORY_SKILLS {
                    st.magic_mut().record_cast(role as usize, id);
                }
                st.formulas.get_mut(&6208).unwrap().practice = 7;
            }
            let file = dir.join("Save/4.json");
            st.save_to_path(&file).unwrap();
            let restored = PersistentState::load_from_path(app, &file).unwrap();
            assert_eq!(restored.formulas, st.formulas);
            assert_eq!(restored.formulas[&6208].practice, 7);
            for (role, id) in STORY_SKILLS {
                assert_eq!(restored.magic().progress(role,id).unwrap().uses, 1);
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_lesson_recovery_requires_unambiguous_flags() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let mut j = checkpoint(assets, ui, dir.to_str().unwrap(), ("Q03", "q03", 21000, (101, 89)), |seed| {
            seed.party_mut().set_in_team(1, true);
            for (key, value) in [
                (-32761,4), (-32758,0), (-32754,0), (-32752,1), (-32748,1), (-32743,0),
                (-32742,1), (-32734,0), (-32762,2), (-32756,5), (-32755,2), (-32741,0), (-32737,1),
            ] {
                seed.set_global(key,value);
            }
        });
        j.advance();
        {
            let mut vm = j.route.director.sce_vm_mut();
            let mut st = vm.global_state_mut().persistent_state_mut();
            assert!(st.formulas.is_empty());
            for (role, id) in STORY_SKILLS {
                assert!(st.magic().progress(role,id).is_none());
            }
            for (key, value) in [
                (-32761,5), (-32758,1), (-32754,1), (-32748,2), (-32743,1),
                (-32742,3), (-32734,2), (-32762,3), (-32756,4), (-32755,4), (-32741,1),
                (-32737,3), (i16::MIN,130900),
            ] {
                st.set_global(key,value);
            }
            drop(st);
            vm.recover_story_lessons();
        }
        j.advance();
        let mut vm = j.route.director.sce_vm_mut();
        {
            let mut st = vm.global_state_mut().persistent_state_mut();
            assert_eq!(st.formulas.len(), 7);
            assert!(!st.formulas.contains_key(&6230));
            for (role, id) in STORY_SKILLS {
                assert_eq!(st.magic().progress(role,id).is_some(), id != 4106);
            }
            st.magic_mut().record_cast(0,4101);
            st.set_global(i16::MIN,131000);
        }
        vm.recover_story_lessons();
        assert!(!vm.is_busy());
        let st = vm.global_state().persistent_state();
        assert!(st.magic().progress(0,4106).is_some());
        assert_eq!(st.magic().progress(0,4101).unwrap().uses, 1);
    });
}
