use super::*;
use crate::openpal3::{
    combat::presentation_host::lineup_tests::{hud_context, render},
    states::stats::Attributes,
    ui_art::fixture,
};

#[test]
#[ignore = "uses original PAL3_ASSET_PATH and CPU battle scenes"]
fn shipped_animated_victory_on_m02() {
    let _ui = TRIAL_UI.lock().unwrap_or_else(|err| err.into_inner());
    for (w, h, skip) in [(1280, 768, false), (960, 544, true), (960, 544, false)] {
        run_m02(w, h, skip, 17, false);
    }
}

#[test]
#[ignore = "uses original PAL3_ASSET_PATH and CPU battle scenes"]
fn shipped_victory_gain_and_item_chain() {
    let _ui = TRIAL_UI.lock().unwrap_or_else(|err| err.into_inner());
    for (w, h) in [(1280, 768), (960, 544)] {
        run_m02(w, h, false, 17, true);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m02_four_and_three_enemy_device_lineups() {
    let _ui = TRIAL_UI.lock().unwrap_or_else(|err| err.into_inner());
    for role in [25, 24] {
        run_m02(960, 544, false, role, false);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m02_six_matching_enemies_complete_combat_and_settlement() {
    // Stress all enemy slots. This is a synthetic lineup, not a device log.
    let _ui = TRIAL_UI.lock().unwrap_or_else(|err| err.into_inner());
    run_m02(960, 544, false, 26, false);
}

fn run_m02(w: u32, h: u32, skip: bool, role: u8, chain: bool) {
    use mini_fs::{Entries, MiniFs, Store};
    use std::{io, path::Path};

    struct TraceReads {
        inner: MiniFs,
        paths: Rc<RefCell<Vec<String>>>,
    }

    impl Store for TraceReads {
        type File = mini_fs::File;

        fn open_path(&self, path: &Path) -> io::Result<Self::File> {
            self.paths
                .borrow_mut()
                .push(path.to_string_lossy().to_lowercase());
            self.inner.open_path(&Path::new("/").join(path))
        }

        fn entries_path(&self, path: &Path) -> io::Result<Entries<'_>> {
            self.inner.entries_path(&Path::new("/").join(path))
        }
    }

    let paths = Rc::new(RefCell::new(Vec::new()));
    let reads = TraceReads {
        inner: packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None),
        paths: paths.clone(),
    };
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(MiniFs::new(false).mount("/", reads)),
    ));
    fixture::install(&assets);
    let mut save = PersistentState::new("OpenPAL3".into());
    save.set_scene_name("M02".into(), "1".into());
    let data = assets.stats_data();
    for (slot, level) in [(0, if chain { 43 } else { 4 }), (1, 5)] {
        save.party_mut().set_in_team(slot, true);
        for _ in save.stats().character(slot).unwrap().level()..level {
            assert!(save.advance_level(slot, &data));
        }
        assert!(save.stats_mut().add_base_attributes(
            slot,
            Attributes {
                attack: 240,
                defense: 80,
                ..Default::default()
            },
            &data
        ));
    }
    if chain {
        // Put the temporary caster one point short of the next skill and
        // prepare actual wind proficiency. Settlement generates the notices.
        let missing =
            data.experience_threshold(44) - 1 - save.stats().character(0).unwrap().experience();
        assert!(save.stats_mut().add_experience(0, missing));
        assert!(save.magic().progress(0, 4105).is_none());
        for _ in 0..45 {
            save.magic_mut().record_cast(0, 301);
        }
    }
    save.stats_mut().fill_all_resources(&data);
    let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    let adventure = assets.load_scn("M02", "1");
    scenes.push_scene(adventure.clone());
    adventure.set_active(true);
    let component = scenes.scn_scene().unwrap();
    let scn = component.inner::<ScnScene>();
    scn.bind_current_roles(&mut save);
    scn.snapshot_mechanisms(&mut save);
    save.add_money(111);
    let before = save.money();
    let saved = Rc::new(RefCell::new(save));
    let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), saved.clone());
    state.set_adv_input_enabled(true);
    let (enemies, opening) = match role {
        26 => ([7305; 6], Opening::PartyReady),
        25 => ([7305, 7305, 7306, 7306, 0, 0], Opening::PartyReady),
        24 => ([7307, 7305, 7305, 0, 0, 0], Opening::Normal),
        _ => ([7305, 7305, 7305, 0, 0, 0], Opening::Normal),
    };
    state
        .request_encounter(role, enemies, opening)
        .unwrap();
    let (mut ctx, font) = hud_context(w as f32);
    ctx.io_mut().display_size = [w as f32, h as f32];
    let mut driver = StoryBattleTrial::default();
    let mut amount = None;
    let mut captured = [false; 3];
    let mut banner_frames = 0;
    let mut notice_frames = 0;
    let mut retained_frames = 0;
    let mut party_slid = false;
    let mut seen = Vec::new();
    let mut set_drop = false;
    driver.staged = w == 960;
    if w == 960 && skip {
        // A discarded preparation must restore field updates and must
        // leave the pending encounter and money intact for the retry.
        let mut cancelled = StoryBattleTrial { staged: true, ..Default::default() };
        let pending = state.story_battle().current().unwrap().id;
        assert!(cancelled.update(&mut state, &scenes, ctx.frame(), 0., TrialInput::default()));
        ctx.render();
        assert_eq!(cancelled.loading_progress(), Some(0.));
        assert!(adventure.visible() && !adventure.is_active());
        drop(cancelled);
        assert!(adventure.visible() && adventure.is_active());
        assert_eq!(state.story_battle().current().unwrap().id, pending);
        assert_eq!(saved.borrow().money(), before);
    }
    let mut progress = 0.;
    let mut entered = false;
    paths.borrow_mut().clear();
    for frame in 0..3000 {
        if entered {
            paths.borrow_mut().clear();
        }
        let mut pad = TrialInput::default();
        // Simulate separate press edges. Cancel cannot undo a victory. A tap
        // dismisses only the banner; holding it must not skip the admission.
        if skip {
            pad.cancel = banner_frames == 1 || notice_frames == 1;
            ctx.io_mut().mouse_pos = [w as f32 / 2., h as f32 / 2.];
            ctx.io_mut().mouse_down[0] = banner_frames == 3 && !captured[1];
            pad.confirm = notice_frames == 3 && retained_frames == 0 || retained_frames == 3;
        }
        if let Some(active) = &mut driver.active {
            let host = &mut active.host;
            if chain && !set_drop {
                set_drop = true;
                // Control the otherwise random corpse drop in the test only.
                let battle = host.commands_mut_for_test().battle_mut_for_test();
                let target = (5..ACTOR_SLOTS)
                    .find(|&i| battle.actor(i).is_some())
                    .unwrap();
                battle.actor_mut_for_test(target).extra_drop = 6101;
            }
            // Let the skill notice expire naturally. Pressing through it also
            // dismisses a following spell rank in the same native scan.
            if chain && active.result_panel.notice.is_some() && frame % 13 == 0 && seen.len() != 2 {
                pad.confirm = true;
            }
            host.arena().scene.set_active(true);
            if active.result.is_none() && !host.has_pending_presentations() {
                let ready = host.commands().ready_actors().find(|&i| i < 2);
                if let Some(slot) = ready
                    && host.select_source(slot)
                {
                    assert!((5..ACTOR_SLOTS).any(|enemy| host.select_attack_target(enemy)));
                }
            }
        }
        assert_eq!(saved.borrow().money(), before);
        assert!(driver.update(&mut state, &scenes, ctx.frame(), 1. / 30., pad));
        let draw = ctx.render();
        if let Some(now) = driver.loading_progress() {
            assert!(w == 960 && !entered && now >= progress && now < 1.);
            assert!(!adventure.is_active() && adventure.visible());
            assert!(std::ptr::eq(&*scenes.scene().unwrap(), &*adventure));
            progress = now;
            continue;
        }
        let files = paths.borrow();
        if !entered {
            assert_eq!(frame > 0, w == 960);
            assert!(adventure.visible());
            entered = true;
            let arena_reads = files.iter().filter(|p| p.replace('\\', "/").contains("/cbscene/z08/")).count();
            eprintln!("M02 entry VFS calls={} arena={arena_reads} frames={frame}", files.len());
            for key in ["305/z1.mv3", "305/z3.mv3", "305/b.mv3", "305/g.mv3"] {
                let opens = files.iter()
                    .filter(|p| p.replace('\\', "/").ends_with(key)).count();
                assert!(opens <= 1, "reopened shared clip {key} {opens} times");
            }
            for key in [
                "m02_1_08.dds",
                "flexcam.dat",
                "lang.txt",
                "wd020.wav",
                "wa012.wav",
                "bigwin.tga",
            ] {
                assert_eq!(
                    files.iter().filter(|p| p.ends_with(key)).count(),
                    1,
                    "{key}"
                );
            }
        } else {
            assert!(
                files.is_empty(),
                "Unexpected battle I/O, frame {frame}: {files:?}"
            );
        }
        drop(files);
        assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
        let Some(active) = &driver.active else { break };
        let Some((outcome, plan)) = &active.result else {
            continue;
        };
        assert_eq!(*outcome, BattleOutcome::Victory);
        // Unlike the reference camera test (front seats 1 and 2), play the
        // actual starting formation through the end of the close-up.
        {
            use radiance::math::Mat44;
            let arena = active.host.arena();
            let camera = arena.scene.camera();
            let vp = Mat44::multiplied(
                camera.projection_matrix(),
                &Mat44::inversed(camera.transform().matrix()),
            );
            for slot in [0, 1] {
                let p = arena.rest_positions[slot].unwrap();
                let [x, y] =
                    crate::scripting::sce::project_world_point(&vp, p, [w as f32, h as f32])
                        .unwrap();
                assert!(
                    x > 0. && x < w as f32 && y > 0. && y <= 0.901 * h as f32,
                    "seat {slot} in {w}x{h}: {x}, {y}"
                );
            }
        }
        assert!(active.animated_ending && active.cards.is_some() && active.rewards.is_some());
        let report = plan.report();
        if role == 17 { assert_eq!(report.money_gained, 36); }
        assert!(report.money_gained > 0);
        amount = Some(report.money_gained);
        let victory = active
            .host
            .ending()
            .unwrap()
            .victory_presentation()
            .unwrap();
        let panel = victory.panel();
        assert_eq!(panel.rows().len(), 2);
        if chain {
            if let Some(index) = active.result_panel.notice
                && seen.last().map(|&(last, _)| last) != Some(index)
            {
                use crate::openpal3::combat::ending_gains::{Gain, GainPanel};
                let (kind, text, size) = if let Some(n) = victory.gain_notice(index) {
                    let plain = n.panel() == GainPanel::Plain;
                    let kind = match report.gains[seen.len()] {
                        Gain::Level { .. } => "level",
                        Gain::LearnedSpell { .. } if plain => "skill",
                        Gain::LearnedSpell { .. } => "learn",
                        Gain::SpellLevel { .. } => "rank",
                    };
                    (
                        kind,
                        n.text(),
                        if plain { [232., 64.] } else { [302., 74.] },
                    )
                } else {
                    let n = victory.reward_notice(index).unwrap();
                    (
                        if n.is_money() { "money" } else { "item" },
                        n.text(),
                        [358., 90.],
                    )
                };
                seen.push((index, kind));
                check_notice(draw, text, size);
                if std::env::var_os("PAL3_UI_PREVIEW").is_some() {
                    fixture::capture_on(
                        &format!("ending-chain-{kind}"),
                        draw,
                        &font,
                        render(active.host.arena(), w, h, 0),
                    );
                }
            }
            continue;
        }
        let stage = if active.ending_banner {
            assert!(!panel.visible());
            banner_frames += 1;
            if banner_frames == 36 && std::env::var_os("PAL3_UI_PREVIEW").is_some() {
                fixture::capture_on(
                    "ending-victory",
                    draw,
                    &font,
                    render(active.host.arena(), w, h, 0),
                );
            }
            0
        } else if let Some(n) = active
            .result_panel
            .notice
            .and_then(|i| victory.reward_notice(i))
        {
            assert!(captured[1] && n.is_money());
            assert_eq!(n.text(), format!("得到 {} 文钱", report.money_gained));
            notice_frames += 1;
            2
        } else if active.result_panel.money_notice.is_some() {
            if retained_frames == 0 {
                check_draw(draw, 2);
            }
            retained_frames += 1;
            continue;
        } else if panel.visible() {
            let rows = panel.rows();
            party_slid |= rows[0].position[1] > rows[1].position[1];
            if !rows.iter().all(|row| {
                row.position[1] == 0 && row.experience == Some(row.character.earned_experience)
            }) {
                continue;
            }
            assert!(captured[0] && party_slid);
            1
        } else {
            continue;
        };
        if !captured[stage] {
            check_draw(draw, stage);
            captured[stage] = true;
            if std::env::var_os("PAL3_UI_PREVIEW").is_some() {
                fixture::capture_on(
                    ["ending-win", "ending-exp", "ending-money"][stage],
                    draw,
                    &font,
                    render(active.host.arena(), w, h, 0),
                );
            }
        }
    }
    if chain {
        assert_eq!(
            seen.iter().map(|s| s.1).collect::<Vec<_>>(),
            ["level", "skill", "rank", "learn", "money", "item"]
        );
        assert_eq!(saved.borrow().stats().character(0).unwrap().level(), 44);
        assert!(saved.borrow().magic().progress(0, 302).is_some());
        assert!(saved.borrow().magic().progress(0, 4105).is_some());
        assert_eq!(saved.borrow().inventory().quantity(6101), 1);
    } else if skip {
        assert_eq!((banner_frames, notice_frames), (3, 3));
        assert!(retained_frames >= 3 && retained_frames < 120);
    } else {
        assert!((89..=92).contains(&banner_frames));
        assert!((149..=152).contains(&notice_frames));
        assert!(retained_frames >= 149);
    }
    let amount = amount.unwrap();
    if !chain {
        assert_eq!(captured, [true; 3]);
    }
    assert!(entered && driver.active.is_none() && adventure.is_active() && adventure.visible());
    assert_eq!(saved.borrow().money(), before + amount);
    assert!(!driver.update(
        &mut state,
        &scenes,
        ctx.frame(),
        1. / 30.,
        TrialInput::confirmation(true)
    ));
    ctx.render();
    assert_eq!(saved.borrow().money(), before + amount);
    scenes.unload_all_scenes();
}

// Verify the actual draw list, including the amount ink, not just the
// presence of a money event in the scheduler.
fn check_draw(draw: &imgui::DrawData, stage: usize) {
    let [w, h] = draw.display_size;
    let s = (w / 1280.).min(h / 768.);
    let x = w * 0.1;
    let quads: Vec<_> = draw
        .draw_lists()
        .flat_map(|list| list.vtx_buffer().chunks_exact(4))
        .collect();
    let quad = |l: f32, t: f32, width: f32, height: f32| {
        quads
            .iter()
            .position(|q| {
                let diff = [
                    q[0].pos[0] - l,
                    q[0].pos[1] - t,
                    q[2].pos[0] - l - width * s,
                    q[2].pos[1] - t - height * s,
                ];
                diff.into_iter().all(|v| v.abs() < 0.1)
            })
            .expect("missing or misplaced ending sprite")
    };
    if stage == 0 {
        quad(x + 150. * s, 113. * s, 152., 349.);
        return;
    }
    quad(x, 0., 256., 256.);
    quad(x + 200. * s, 0., 256., 256.);
    quad(x + 215. * s, -15. * s, 128., 128.);
    quad(x + 66. * s, -19. * s, 64., 128.);
    assert!(
        !quads
            .iter()
            .any(|q| q[0].pos == [0., 0.] && q[2].pos == [w, h])
    );
    if stage == 2 {
        let frame = quad(w / 2. - 179. * s, h / 2. - 45. * s, 358., 90.);
        let ink = &quads[frame + 1..];
        // 得到 36 文钱 — 6 visible glyphs. No legacy Continue button.
        assert_eq!(ink.len(), 6);
        for vertex in ink.iter().flat_map(|q| q.iter()) {
            assert!((vertex.pos[0] - w / 2.).abs() < 150. * s);
            assert!((vertex.pos[1] - h / 2.).abs() < 28. * s);
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_m02_field_cost() {
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None)),
    ));
    let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    let scene = assets.load_scn("M02", "1");
    scenes.push_scene(scene.clone());
    let component = scenes.scn_scene().unwrap();
    let scn = component.inner::<ScnScene>();
    let mut save = PersistentState::new("OpenPAL3".into());
    scn.bind_current_roles(&mut save);
    let started = std::time::Instant::now();
    let mut found = 0;
    for _ in 0..180 {
        std::hint::black_box(scn.update_mechanisms(1./30.));
        found += usize::from(scn.get_role_entity(18).is_some());
        assert!(scn.get_role_entity(7777).is_none());
    }
    eprintln!("M02 mechanism loop us={} found={found}",started.elapsed().as_micros());
    assert_eq!(found, 180);
    let actor = std::time::Instant::now();
    for _ in 0..90 { scene.update(1./30.); }
    eprintln!("M02 entity loop us={}",actor.elapsed().as_micros());
    scenes.unload_all_scenes();
}

// Check glyph vertices against the visible interior. The six elemental
// frames in particular have thick side rails and 58 transparent rows.
fn check_notice(draw: &imgui::DrawData, text: &str, [width, height]: [f32; 2]) {
    let [w, h] = draw.display_size;
    let s = (w / 1280.).min(h / 768.);
    let mut center = draw
        .draw_lists()
        .flat_map(|list| list.vtx_buffer().chunks_exact(4))
        .filter(|q| q[2].pos[1] > h * 0.4 && q[0].pos[1] < h * 0.6);
    let frame = center.next().expect("missing frame");
    for (i, dim) in [width, height].into_iter().enumerate() {
        let mid = draw.display_size[i] / 2.;
        assert!((frame[0].pos[i] - mid + dim * s / 2.).abs() < 0.1, "{text}");
        assert!((frame[2].pos[i] - mid - dim * s / 2.).abs() < 0.1, "{text}");
    }
    let mut count = 0;
    for glyph in center {
        count += 1;
        for v in glyph {
            assert!(
                (v.pos[0] - w / 2.).abs() <= (width / 2. - 20.) * s,
                "{text} x={}",
                v.pos[0]
            );
            assert!(
                (v.pos[1] - h / 2.).abs() <= (height / 2. - 12.) * s,
                "{text} y={}",
                v.pos[1]
            );
        }
    }
    assert_eq!(
        count,
        text.chars().filter(|c| !c.is_whitespace()).count(),
        "{text}"
    );
}

#[test]
#[ignore = "uses original PAL3_ASSET_PATH, game labels and fonts"]
fn shipped_reward_frame_margins() {
    use crate::openpal3::combat::{
        ending_gains::{Gain, GainLabels, GainNotice, GainPanel},
        ending_rewards::{Reward, RewardLabels, RewardNotice},
    };
    use radiance_scripting::services::sprite::SpriteUploader;
    let _ui = TRIAL_UI.lock().unwrap_or_else(|err| err.into_inner());
    let assets = fixture::shipped();
    let data = assets.stats_data();
    let art = assets.ui_art().unwrap();
    let uploader = SpriteUploader::new(&art.cache.borrow());
    let labels = GainLabels::load(&assets).unwrap();
    let rewards = RewardLabels::load(&assets).unwrap();
    let mut gains = GainNoticeOverlay::load(&assets, &uploader).unwrap();
    let items = RewardNoticeOverlay::load(&assets, &uploader).unwrap();
    for [w, h] in [[1280., 768.], [960., 544.]] {
        let (mut ctx, font) = hud_context(w);
        ctx.io_mut().display_size = [w, h];
        let scale = h / 768.;
        let origin = [w * 0.5 - 400. * scale, h * 0.5 - 300. * scale];
        let mut panels = [false; 7];
        let mut gain_count = 0;
        let mut item_count = 0;
        let mut check_gain = |gain| {
            let mut n = GainNotice::new(gain, &labels, &data, 0.).unwrap();
            let step = n.advance_to(0., EndingUiInput::default(), true).unwrap();
            gains.apply(&n, &step);
            gains
                .draw(ctx.frame(), &mut *art.cache.borrow_mut(), origin, scale)
                .unwrap();
            panels[n.panel() as usize] = true;
            let size = if n.panel() == GainPanel::Plain {
                [232., 64.]
            } else {
                [302., 74.]
            };
            let draw = ctx.render();
            check_notice(draw, n.text(), size);
            if matches!(
                gain,
                Gain::LearnedSpell {
                    role: 0,
                    spell: 4106
                }
            ) {
                fixture::capture("ending-long-skill", draw, &font);
            }
            gain_count += 1;
        };
        for role in 0..5 {
            check_gain(Gain::Level { role, level: 100 });
            for m in data
                .magics()
                .filter(|m| m.usable_by[role as usize] && m.kind <= 3)
            {
                check_gain(Gain::LearnedSpell { role, spell: m.id });
                if m.kind != 0 {
                    check_gain(Gain::SpellLevel {
                        role,
                        spell: m.id,
                        level: 4,
                    });
                }
            }
        }
        assert_eq!(panels, [true; 7]);
        for item in data.items().filter(|item| !item.name.is_empty()) {
            let n = RewardNotice::new(
                Reward::Item {
                    id: item.id,
                    count: 99,
                },
                &rewards,
                &data,
                0.,
            )
            .unwrap();
            items
                .draw_text(
                    ctx.frame(),
                    &mut *art.cache.borrow_mut(),
                    origin,
                    scale,
                    n.text(),
                )
                .unwrap();
            check_notice(ctx.render(), n.text(), [358., 90.]);
            item_count += 1;
        }
        println!("{}x{}: {gain_count} gains and {item_count} items", w, h);
        let text = "景天学会 倾国银弹波";
        crate::openpal3::combat::ending_rewards::draw_notice_fallback(
            ctx.frame(),
            text,
            origin,
            scale,
        );
        check_notice(ctx.render(), text, [358., 90.]);
    }
}
