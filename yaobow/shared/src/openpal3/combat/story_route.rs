//! Real SCE branches and combat scenes. Only field traversal and staging are omitted.
use super::*;
use crate::openpal3::states::stats::Attributes;

#[test]
#[ignore = "requires original PAL3_ASSET_PATH, Windows scene and UI backends"]
fn shipped_sword_to_ending() {
    with_scene_assets(|assets, ui| {
        for (pick, win, ending) in [
            (Key::Num1, true, "END5"),
            (Key::Num2, false, "END2"),
            (Key::Num1, false, "END1"),
        ] {
            sword_route(assets, ui, pick, win, ending);
        }
    });
}

fn sword_route(assets: &Rc<AssetManager>, ui: &Rc<UiManager>, pick: Key, win: bool, ending: &str) {
    let data = assets.stats_data();
    let slot_dir = TestSlot::new();
    let mut save = PersistentState::new(slot_dir.app().into());
    save.set_global(i16::MIN, 140900);
    for slot in 0..=4 {
        save.party_mut().set_in_team(slot, slot != 4);
        let level = save.stats().character(slot).unwrap().level();
        for _ in level..99 {
            assert!(save.advance_level(slot, &data));
        }
        assert!(save.stats_mut().add_base_attributes(
            slot,
            Attributes {
                hp: if win { 18000 } else { 8000 },
                attack: 5000,
                ..Default::default()
            },
            &data
        ));
    }
    assert!(save.add_item(6603, 1, &data));
    save.stats_mut().fill_all_resources(&data);
    let persistent = Rc::new(RefCell::new(save));
    let audio = Rc::new(MatchingAudio {
        wav: Arc::new(vec![]),
        plays: Arc::default(),
    });
    let state = GlobalState::new(assets.clone(), audio.clone(), persistent.clone());
    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    let input = Rc::new(RefCell::new(SyntheticInputBridge::new(Rc::new(
        RefCell::new(IdleInput),
    ))));
    let mut vm = SceVm::new(
        audio,
        input.clone(),
        ui.clone(),
        manager.clone(),
        assets.load_sce("m24"),
        "m24".into(),
        assets.clone(),
        state,
        None,
        ComRc::from_object(Dialog),
        ComRc::from_object(Hud::default()),
    );
    vm.state_mut().set_fast_forward(true);
    let movies = Rc::new(RefCell::new(Vec::new()));
    let seen = movies.clone();
    let keys = input.clone();
    vm.state_mut().context_mut().command_filter = Some(Box::new(move |op, cmd| {
        match op {
            65 => {
                keys.borrow().tap(pick);
                true
            }
            66 => {
                // Number keys also save on the field. Release before control returns.
                keys.borrow().end_frame();
                true
            }
            115 => {
                seen.borrow_mut()
                    .push(cmd.debug().split('"').nth(1).unwrap().to_owned());
                true
            }
            // Camera, field actors, dialogue staging, same-map reloads, audio and FX.
            20..=29
            | 32
            | 34..=37
            | 42
            | 62
            | 63
            | 67..=72
            | 79
            | 85
            | 86
            | 88
            | 89
            | 116
            | 118
            | 133..=135
            | 142..=144
            | 148
            | 155
            | 201
            | 203
            | 207
            | 209
            | 210
            | 221
            | 250 => false,
            _ => true,
        }
    }));
    let director = AdventureDirector {
        props: RefCell::new(AdventureDirectorProps {
            input_engine: input.clone(),
            scene_manager: manager.clone(),
            sce_vm: vm,
            ui: ui.clone(),
            combat_trial: StoryBattleTrial::default(),
            encounter_rng: CombatRng::new(6),
            map: Default::default(),
            field_jump: None,
            ladder: None,
            pointer: Default::default(),
            camera_rotation: 0.,
            layer_switch_triggered: false,
            hazard_cooldown: 0.,
            pending_load: None,
            agent_bridge: None,
        }),
    };
    let mut fights = 0;
    let mut swapped = false;
    let mut title = false;
    let mut balance = persistent.borrow().money();
    let dt = 1. / 30.;
    for (scene, area, proc_id, plot) in [
        ("m24", "6", 1004, 150100),
        ("q08", "q08p", 1012, 150200),
        ("q08", "q08p", 1013, 150900),
        ("m25", "1", 1001, 151100),
        ("m25", "3", 1004, 151100),
    ] {
        eprintln!("{ending} entering {scene}/{area} proc {proc_id}");
        assert!(!title);
        if proc_id != 1013 {
            persistent
                .borrow_mut()
                .set_scene_name(scene.into(), area.into());
            let mut props = director.props_mut();
            props.create_scene(false).unwrap();
            props.restore_scene();
            props
                .sce_vm
                .state_mut()
                .context_mut()
                .set_sce(Rc::new(assets.load_sce(scene)), scene.into());
        }
        director
            .sce_vm_mut()
            .global_state_mut()
            .set_adv_input_enabled(false);
        director.sce_vm_mut().call_proc(proc_id);
        for frame in 0..16000 {
            let fighting = director.is_in_combat();
            if director
                .props_mut()
                .combat_trial
                .play_story_frame(!win, &mut swapped)
            {
                input.borrow().tap(Key::GamePadEast);
            }
            ui.update(dt, |_| {
                // Keep fast-forward for field staging. Run the normal director
                // tick, including the zero-delta pickup of a new SCE request.
                assert!(director.props_mut().do_update(dt).is_none());
                manager.update(dt);
            });
            input.borrow().end_frame();
            let vm = director.sce_vm();
            let lifecycle = vm.global_state().story_battle();
            if !fighting && lifecycle.suspended() {
                let req = lifecycle.current().unwrap();
                let ids = req.enemies.map(|v| v.unwrap_or_default());
                eprintln!("battle {ids:?} at {frame}, money {balance}");
                assert_eq!(
                    ids,
                    [
                        [0, 0, 0, 0, 0, 721],
                        [734, 735, 736, 733, 0, 0],
                        [0, 0, 0, 0, 0, 737],
                        [0, 0, 0, 0, 0, 738]
                    ][fights]
                );
                assert_eq!(req.settings.game_over_enabled, fights != 3);
                assert_eq!(persistent.borrow().money(), balance);
            }
            if fighting && !lifecycle.suspended() {
                let won = fights < 3 || win;
                assert_eq!(
                    lifecycle.script_result(),
                    Some(won),
                    "frame {frame}, swapped {swapped}"
                );
                assert!(manager.scene().unwrap().is_active());
                let money = persistent.borrow().money();
                eprintln!("returned {won} at {frame} money delta {}", money - balance);
                assert_eq!(swapped, fights == 3);
                assert_eq!(
                    money - balance,
                    [5000, 21600, 6000, if win { 9999 } else { 0 }][fights]
                );
                balance = money;
                fights += 1;
            }
            title = vm.state().take_menu_exit();
            if title || !vm.is_busy() {
                break;
            }
        }
        let vm = director.sce_vm();
        assert!(title || !vm.is_busy(), "{:?}", vm.script_progress());
        let p = persistent.borrow();
        assert_eq!(p.get_global(i16::MIN), Some(plot));
        let chosen = if pick == Key::Num1 { 1 } else { 2 };
        assert_eq!(p.favor(chosen), 10);
        assert_eq!(p.get_global(i16::MIN + 3 - chosen as i16), Some(-1));
        assert!(!p.party().contains(3 - chosen));
        let expected = match plot {
            150100 => vec![0, chosen, 3],
            150200 => vec![0, chosen, 3, 4],
            _ => vec![0],
        };
        assert_eq!(p.party().members().collect::<Vec<_>>(), expected);
        assert_eq!(p.money(), balance);
    }
    let vm = director.sce_vm();
    assert!(title && !vm.state().take_menu_exit());
    assert!(!vm.global_state().adv_input_enabled());
    assert_eq!(fights, 4);
    eprintln!("movies {:?}", movies.borrow());
    assert!(
        movies
            .borrow()
            .ends_with(&[ending.to_owned(), "END".to_owned()])
    );
}

// Start at each original CombatBoss instruction and let the VM dispatch
// it and enter the arena. No menu, direct battle request or result injection.
#[test]
#[ignore = "requires original PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_story_default_dispatches_all_43_calls_and_waits() {
    with_scene_assets(|assets, ui| {
        #[rustfmt::skip]
        let cases = [
            ("m02", 1001, 1526, [0, 0, 0, 701, 701, 0]),
            ("m03", 1002, 1129, [705, 705, 705, 705, 0, 0]),
            ("m08", 1002, 431, [0, 0, 0, 0, 0, 707]),
            ("m09", 1002, 205, [0, 0, 0, 0, 0, 708]),
            ("m10", 1002, 415, [0, 0, 0, 0, 0, 710]),
            ("m10", 1003, 1407, [0, 0, 0, 0, 0, 711]),
            ("m10", 1004, 908, [0, 0, 0, 0, 0, 712]),
            ("m10", 1005, 405, [0, 0, 0, 0, 0, 726]),
            ("m15", 1001, 6804, [0, 0, 0, 7318, 7318, 7318]),
            ("m15", 1004, 2866, [0, 0, 0, 0, 0, 717]),
            ("m16", 1001, 5621, [0, 719, 0, 718, 718, 0]),
            ("m17", 1001, 1093, [0, 0, 0, 0, 0, 720]),
            ("m19", 1001, 3534, [0, 0, 0, 0, 0, 722]),
            ("m20", 1002, 1290, [0, 0, 0, 0, 0, 725]),
            ("m21", 1001, 136, [0, 0, 0, 723, 724, 0]),
            ("m21", 1002, 136, [0, 0, 0, 723, 724, 0]),
            ("m22", 1008, 3117, [0, 0, 0, 0, 0, 721]),
            ("m22", 1009, 1514, [0, 0, 0, 0, 0, 726]),
            ("m22", 1009, 1733, [0, 0, 0, 0, 0, 727]),
            ("m23", 1002, 838, [0, 0, 0, 728, 729, 0]),
            ("m23", 1002, 5729, [0, 0, 0, 730, 730, 0]),
            ("m23", 1002, 5809, [0, 0, 0, 0, 0, 731]),
            ("m24", 1001, 1826, [0, 0, 0, 0, 0, 732]),
            ("m25", 1004, 1645, [0, 0, 0, 0, 0, 738]),
            ("Q01", 1005, 4620, [0, 0, 0, 706, 706, 0]),
            ("Q02", 1005, 4355, [701, 701, 701, 0, 0, 0]),
            ("Q02", 1005, 5056, [701, 702, 702, 701, 0, 0]),
            ("Q02", 1004, 501, [0, 0, 0, 701, 701, 0]),
            ("Q02", 1004, 950, [0, 0, 0, 704, 704, 0]),
            ("Q05", 1006, 2017, [706, 706, 706, 706, 0, 0]),
            ("Q05", 1006, 2170, [714, 714, 714, 714, 714, 714]),
            ("Q05", 1006, 2633, [0, 0, 0, 715, 715, 715]),
            ("Q07", 104, 2083, [0, 0, 0, 0, 0, 709]),
            ("Q08", 1024, 2995, [0, 0, 0, 0, 0, 721]),
            ("Q08", 1024, 3454, [734, 735, 736, 733, 0, 0]),
            ("Q08", 1024, 4097, [0, 0, 0, 0, 0, 737]),
            ("Q08", 1025, 2975, [0, 0, 0, 0, 0, 721]),
            ("Q08", 1025, 3434, [734, 735, 736, 733, 0, 0]),
            ("Q08", 1025, 4077, [0, 0, 0, 0, 0, 737]),
            ("Q09", 1001, 2399, [0, 0, 0, 0, 0, 716]),
            ("Q09", 1003, 1774, [0, 7367, 0, 7367, 7367, 0]),
            ("Q09", 1003, 1822, [0, 7370, 0, 7367, 7367, 0]),
            ("Q09", 1003, 1870, [0, 7370, 0, 7370, 7370, 0]),
        ];
        assert_eq!(cases.len(), 43);
        // Hold terrain constant to exercise every enemy setup independently
        // of route staging. The ending test above changes scenes as well.
        for (name, pid, offset, enemies) in cases {
            eprintln!("Checking {name}/{pid}+{offset}");
            let audio = Rc::new(MatchingAudio {
                wav: Arc::default(),
                plays: Arc::default(),
            });
            let save = Rc::new(RefCell::new(PersistentState::new("story-dispatch".into())));
            let mut global = GlobalState::new(assets.clone(), audio.clone(), save);
            global.set_adv_input_enabled(true);
            let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
            let field = assets.load_scn("q01", "x");
            scenes.push_scene(field.clone());
            field.set_active(true);
            let mut vm = SceVm::new(
                audio,
                Rc::new(RefCell::new(IdleInput)),
                ui.clone(),
                scenes.clone(),
                assets.load_sce(name),
                name.into(),
                assets.clone(),
                global,
                None,
                ComRc::from_object(Dialog),
                ComRc::from_object(Hud::default()),
            );
            // Start at the original modifiers where present. Skip staging
            // (actor/camera commands) only up to the first CombatBoss.
            let (start, rounds, must_fail, game_over) = match (name, pid) {
                ("m10", 1003) => (1395, 15, false, false),
                ("m10", 1005) => (397, i32::MAX, true, false),
                ("m22", 1008) => (3086, 20, false, true),
                ("m25", 1004) => (1618, i32::MAX, false, false),
                _ => (offset, i32::MAX, false, true),
            };
            vm.state_mut().call_proc(pid);
            vm.state_mut().context_mut().jump_to(start);
            let mut seen = false;
            vm.state_mut().context_mut().command_filter = Some(Box::new(move |op, _| {
                assert!(!seen, "ran past {name}/{pid}+{offset} before settlement");
                seen = op == 80;
                matches!(op, 80 | 82 | 83 | 131)
            }));
            let vm = RefCell::new(vm);
            ui.update(1. / 30., |_| {
                let mut vm = vm.borrow_mut();
                for _ in 0..8 {
                    vm.update(1. / 30.);
                    if vm.global_state().story_battle().suspended() {
                        break;
                    }
                }
                let state = vm.global_state();
                let req = state.story_battle().current().expect("missing CombatBoss request");
                assert_eq!(req.enemies.map(|id| id.unwrap_or_default()), enemies);
                assert!(req.encounter_role.is_none());
                assert!(!state.adv_input_enabled());
                assert_eq!(req.settings.must_fail, must_fail);
                assert_eq!(req.settings.game_over_enabled, game_over);
                assert_eq!(req.settings.max_rounds, rounds);
                let id = req.id;
                vm.update(1. / 30.);
                let lifecycle = vm.global_state().story_battle();
                assert!(lifecycle.suspended());
                assert_eq!(lifecycle.current().unwrap().id, id);

                let mut driver = StoryBattleTrial::default();
                assert!(driver.update(
                    vm.global_state_mut(),
                    &scenes,
                    ui.ui(),
                    0.,
                    trial::TrialInput::default(),
                ));
                assert!(!field.is_active(), "battle did not open at {name}/{pid}+{offset}");
                assert!(!std::ptr::eq(&*scenes.scene().unwrap(), &*field));
                assert!(vm.global_state().story_battle().suspended());
            });
        }
    });
}
