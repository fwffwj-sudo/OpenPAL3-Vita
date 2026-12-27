//! Activate the shipped type-16 objects from walkable cells. No direct
//! procedure calls or edits to field flags after loading the checkpoint.
use super::*;
use crate::openpal3::states::{persistent_state::PAL3_APP_NAME, stats::Resource};
use radiance::comdef::{IEntityExt, ISceneExt};

const DT: f32 = 1. / 30.;

fn approach(scene: &ScnScene, object: i32, proc: u32) -> (usize, Vec3) {
    let flag = scene.get_root_object(object).unwrap().transform().borrow().position();
    let nav = scene.nav();
    for layer in 0..nav.layer_count() {
        let Some((x, z)) = nav.cell_at(layer, &flag) else { continue };
        for radius in 0i32..=8 {
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    if dx.abs().max(dz.abs()) != radius
                        || !nav.get(layer, x + dx, z + dz).is_some_and(|p| p.distance_to_border > 0)
                    {
                        continue;
                    }
                    let pos = layer_cell(scene, layer, x + dx, z + dz);
                    if scene.test_item_trigger(&pos) == Some(proc)
                        && scene.test_nav_trigger(layer, &pos).is_none()
                    {
                        return (layer, pos);
                    }
                }
            }
        }
    }
    panic!("no approach for {object} {flag:?}");
}

fn press(r: &Route, key: Key) {
    r.input.borrow().tap(key);
    r.tick(DT);
    r.input.borrow().end_frame();
    for _ in 0..3 {
        r.tick(DT);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_encamp_field_reentry_payout_and_reload() {
    with_scene_assets(|assets, ui| {
        crate::openpal3::ui_art::fixture::install(assets);
        let data = assets.stats_data();
        for (map, room, stage, object, proc, flag) in [
            ("M06", "1", 21300, 8, 119, "WZ07"),
            ("Q08", "q08", 40700, 22, 185, "WZ08"),
            ("Q08", "q08f", 50100, 19, 185, "WZ08"),
            ("Q08", "q08p", 90200, 25, 185, "WZ08"),
            ("M15", "2", 80500, 30, 122, "WZ09"),
            ("Q14", "q14", 120400, 20, 107, "WZ10"),
        ] {
            let slot = TestSlot::new();
            let dir = slot.0.join(PAL3_APP_NAME);
            let app = dir.to_str().unwrap();
            let mut seed = PersistentState::new(app.into());
            seed.set_scene_name(map.into(), room.into());
            seed.set_global(i16::MIN, stage);
            seed.skip_field_battles = true;
            let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
            manager.push_scene(assets.load_scn(map, room));
            let (layer, position) = {
                let comp = manager.scn_scene().unwrap();
                approach(comp.inner::<ScnScene>(), object, proc)
            };
            manager.pop_scene();
            eprintln!("encamp {map}/{room} layer {layer} {position:?}");
            seed.set_nav_layer(layer);
            seed.set_position(position);
            seed.stats_mut().set_resource(0, Resource::Hp, 1, &data);
            seed.try_save(1).unwrap();
            let trace = Entrances::default();
            let r = Route::load_with_audio(app, assets, ui, "wg005", Default::default(), trace.clone());
            let field = r.manager.scene().unwrap();
            let hp = || r.director.sce_vm().global_state().persistent_state()
                .stats().character(0).unwrap().current().hp;
            let open = || {
                press(&r, Key::GamePadEast);
                let scene = r.manager.scene().unwrap();
                assert!(scene.find_named("CAMP", false).is_some(), "{map}/{room} {proc}");
                assert!(scene.find_named(flag, false).is_some());
                assert!(scene.find_named("CAMP_0", false).is_some());
                assert!(scene.find_named("CAMP_1", false).is_none());
                assert!(r.director.sce_vm().is_busy());
                assert!(!r.director.sce_vm().global_state().adv_input_enabled());
            };
            open();
            press(&r, Key::GamePadSouth);
            r.settle();
            assert_eq!(hp(), 1);
            assert!(std::ptr::eq(&*field, &*r.manager.scene().unwrap()));
            open();
            press(&r, Key::GamePadEast); // instructions
            press(&r, Key::GamePadEast); // spin
            for _ in 0..45 { r.tick(DT); }
            assert_eq!(hp(), 1);
            press(&r, Key::GamePadEast); // brake
            for _ in 0..70 { r.tick(DT); }
            let full = seed.stats().attributes(0, &data).unwrap().hp;
            assert_eq!(hp(), full);
            press(&r, Key::GamePadEast); // result -> meters
            for _ in 0..68 { r.tick(DT); }
            assert!(r.director.sce_vm().is_busy());
            press(&r, Key::GamePadEast);
            r.settle();
            assert!(std::ptr::eq(&*field, &*r.manager.scene().unwrap()));
            assert_eq!(trace.0.borrow().iter().filter(|&&id| id == proc).count(), 2);
            let vm = r.director.sce_vm();
            assert!(vm.global_state().adv_input_enabled());
            let saved = vm.global_state().persistent_state();
            assert_eq!(saved.get_global(i16::MIN), Some(stage));
            saved.try_save(2).unwrap();
            let loaded = PersistentState::try_load(app, 2).unwrap();
            assert_eq!(loaded.stats().character(0).unwrap().current().hp, full);
        }
    });
}
