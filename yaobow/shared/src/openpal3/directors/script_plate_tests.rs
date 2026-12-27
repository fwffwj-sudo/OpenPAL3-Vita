//! The remaining scripted type 33 plates outside M23. Feed the same
//! 12-unit world-space entries to the director as to PAL3 411f60.
use super::*;

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m11_stones_and_m15_mirror_plates() {
    with_scene_assets(|assets, ui| {
        // Map, block, plate, layer, process, outside and inside cells,
        // stop frames (30 and 60 Hz), and vertical deltas for the SCE 90s.
        #[rustfmt::skip]
        let cases = [
            ("m11","1",3,0,501,(39,383),(39,384),[9,16],[18.,18.,18.,19.]),
            ("m11","1",9,1,502,(264,571),(265,571),[9,16],[18.,19.,18.,18.]),
            ("m11","1",15,1,503,(532,528),(533,528),[9,16],[18.,18.,19.,18.]),
            ("m11","1",21,0,504,(512,219),(513,219),[9,16],[19.,19.,18.,18.]),
            ("m11","1",27,1,505,(444,36),(445,36),[9,16],[18.,18.,19.,19.]),
            ("m11","1",33,0,506,(174,32),(173,32),[9,16],[19.,18.,18.,18.]),
            ("m11","1",39,1,507,(34,189),(34,188),[8,15],[18.,19.,18.,18.]),
            ("M15","2",4,1,103,(219,164),(220,164),[9,16],[0.;4]),
            ("M15","3",2,0,104,(9,163),(8,163),[9,16],[0.;4]),
        ];
        for (map, block, id, layer, pid, start, goal, stop, offsets) in cases {
            let stones = map == "m11";
            let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
            manager.push_scene(assets.load_scn(map, block));
            let origin = manager
                .scn_scene()
                .unwrap()
                .inner::<ScnScene>()
                .nav_min_coord(layer);
            manager.pop_scene();
            let point = |(x, z): (i32, i32)| {
                Vec3::new(
                    origin.x + (x as f32 + 0.5) * 12.,
                    0.,
                    origin.z + (z as f32 + 0.5) * 12.,
                )
            };
            let (from, to) = (point(start), point(goal));
            for (hz, stop) in [30, 60].into_iter().zip(stop) {
                let key = format!("{map}/{block} #{id} -> {pid}, {hz} Hz");
                eprintln!("scripted plate {key}");
                let slot = TestSlot::new();
                let mut seed = PersistentState::new(slot.app().into());
                seed.stats_mut().fill_all_resources(&assets.stats_data());
                seed.set_scene_name(map.into(), block.into());
                seed.set_nav_layer(layer);
                seed.set_position(from);
                seed.try_save(1).unwrap();
                let plays = Arc::new(AtomicUsize::new(0));
                let calls = Entrances::default();
                let route = Route::load_with_audio(
                    slot.app(),
                    assets,
                    ui,
                    if stones { "wg005" } else { "wc012" },
                    plays.clone(),
                    calls.clone(),
                );
                let initial = calls.0.borrow().len();
                assert!(!calls.0.borrow().contains(&pid));
                let component = route.manager.scn_scene().unwrap();
                let scene = component.inner::<ScnScene>();
                let object = |i: i32| scene.get_root_object(i).unwrap();
                let pos = |i| object(i).transform().borrow().position();
                let center = pos(id);
                let bases = stones.then(|| [1, 2, 3, 4].map(|i| pos(id + i).y));
                assert!(!scene.mechanism_input_locked(), "{key}");
                let restored = route.director.controlled_role_position().unwrap();
                assert!(
                    (from.x - restored.x).hypot(from.z - restored.z) < 0.002,
                    "{key} {from:?} {restored:?}"
                );
                // The fixture saved Y=0. On high and underground maps
                // the first walk would now fail the 45-unit step guard.
                let floor = scene.nav().get(layer, start.0, start.1).unwrap();
                if floor.height.abs() > 45. {
                    assert_eq!(restored.y, floor.height, "{key}");
                    let vm = route.director.sce_vm();
                    let saved = vm.global_state().persistent_state();
                    assert_eq!(saved.position().y, floor.height, "{key}");
                }
                route.step_toward(to.x - from.x, to.z - from.z, 12.);
                let at = route.director.controlled_role_position().unwrap();
                assert!(
                    (to.x - at.x).hypot(to.z - at.z) < 0.002,
                    "{key} {to:?} {at:?}"
                );
                assert!(scene.mechanism_input_locked(), "{key}");
                let done = stop + 2 * hz + 1;
                let dt = 1. / hz as f32;
                let trace = std::env::var_os("PAL3_TRACE_PLATES").is_some();
                for frame in 1..=done {
                    assert!(!route.director.can_save_here());
                    route.tick(dt);
                    assert_eq!(
                        scene.mechanism_input_locked(),
                        frame < done,
                        "{key} frame {frame}"
                    );
                    assert_eq!(plays.load(Ordering::Relaxed), 0, "{key}");
                    // proc_begin fires on registration, before executing opcode 79.
                    assert_eq!(
                        calls.0.borrow().len(),
                        initial + usize::from(frame == done),
                        "{key}"
                    );
                    if frame == done {
                        assert_eq!(calls.0.borrow().get(initial), Some(&pid), "{key}");
                    }
                    let role = route.director.controlled_role_position().unwrap();
                    let y = pos(id).y;
                    if trace {
                        eprintln!(
                            "script-frame {map} {block} {id} {hz} {frame} {} {} {} {y}",
                            role.x, role.y, role.z
                        );
                    }
                    if frame == stop {
                        assert_eq!(y, center.y);
                        assert_eq!((role.x, role.z), (center.x, center.z));
                    }
                    if frame == done {
                        assert_eq!(y, center.y - 5.);
                    }
                }
                assert!(route.director.sce_vm().is_busy());
                if stones {
                    assert!(object(id + 5).visible());
                }
                route.tick(dt);
                assert_eq!(calls.0.borrow().get(initial), Some(&pid), "{key}");
                assert_eq!(plays.load(Ordering::Relaxed), 1, "{key}");
                if let Some(bases) = bases {
                    assert!(!object(id + 5).visible());
                    for frame in 0..=hz + 2 {
                        if frame != 0 {
                            route.tick(dt);
                        }
                        if frame + 1 == hz / 2 {
                            scene.snapshot_mechanisms(&mut seed);
                            let saved = seed.mechanism_states(map, block).unwrap();
                            for offset in 1..=4 {
                                assert_eq!(
                                    saved[&((id + offset) as u16)].height,
                                    pos(id + offset).y
                                );
                            }
                        }
                        if trace {
                            eprintln!(
                                "stone-frame {id} {hz} {frame} {} {} {} {}",
                                pos(id + 1).y,
                                pos(id + 2).y,
                                pos(id + 3).y,
                                pos(id + 4).y
                            );
                        }
                    }
                    for (i, (base, dy)) in bases.into_iter().zip(offsets).enumerate() {
                        assert!(
                            (pos(id + i as i32 + 1).y - base - dy).abs() < 0.001,
                            "{key} stone {i}"
                        );
                    }
                    assert_eq!(calls.0.borrow().len(), initial + 1);
                    // A fresh SCN has the original stone positions. Reload
                    // outside the plate to isolate 42b5b0 from recapture.
                    scene.snapshot_mechanisms(&mut seed);
                    seed.try_save(1).unwrap();
                    let restored = Route::load_with_audio(
                        slot.app(),
                        assets,
                        ui,
                        "wg005",
                        plays.clone(),
                        calls.clone(),
                    );
                    let loaded = restored.manager.scn_scene().unwrap();
                    let restored_scene = loaded.inner::<ScnScene>();
                    assert!(!restored_scene.get_root_object(id + 5).unwrap().visible());
                    for offset in 1..=4 {
                        let saved = restored_scene.get_root_object(id + offset).unwrap();
                        assert_eq!(
                            saved.transform().borrow().position().y,
                            pos(id + offset).y,
                            "{key} restore {offset}"
                        );
                    }
                    assert!(!restored_scene.mechanism_input_locked());
                } else {
                    route.settle();
                    let (block, layer, (x, z)) = if pid == 103 {
                        ("3", 0, (6., 153.))
                    } else {
                        ("2", 1, (222., 152.))
                    };
                    let loaded = route.manager.scn_scene().unwrap();
                    let target = loaded.inner::<ScnScene>();
                    assert_eq!(target.sub_name(), block);
                    assert_eq!(
                        route
                            .director
                            .sce_vm()
                            .global_state()
                            .persistent_state()
                            .nav_layer(),
                        layer
                    );
                    let pos = route.director.controlled_role_position().unwrap();
                    let (u, v) = target.scene_coord_to_nav_coord(layer, &pos);
                    assert!(
                        (x - u).abs() < 0.01 && (z - v).abs() < 0.01,
                        "{key} {u} {v}"
                    );
                }
                assert_eq!(plays.load(Ordering::Relaxed), 1, "{key}");
                assert_eq!(calls.0.borrow().iter().filter(|&&v| v == pid).count(), 1);
            }
        }
    });
}
