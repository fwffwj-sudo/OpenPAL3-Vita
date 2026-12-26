use super::*;
use crate::openpal3::{
    loaders::{sce_loader::sce_load_from_file, stats::test_data_with_items},
    states::persistent_state::PersistentState,
};
use fileformats::pal3::gdb::ItemDefinition;
use std::rc::Rc;

#[test]
fn gamepad_appraisal_browse_inspect_select_and_confirm_are_distinct() {
    use Key::*;
    let mut cmd = SceCommandAppraisal::default();
    let press = |cmd: &mut SceCommandAppraisal, key| {
        let action = cmd.key_action(|k| k == key).unwrap();
        cmd.session.act(action, || true)
    };
    assert!(press(&mut cmd, GamePadEast));
    assert!(press(&mut cmd, GamePadR));
    assert_eq!(cmd.session.round, 1);
    assert!(press(&mut cmd, GamePadEast));
    assert!(press(&mut cmd, GamePadL));
    assert_eq!(cmd.session.round, ITEMS.len() - 1);
    assert!(press(&mut cmd, GamePadNorth));
    assert!(press(&mut cmd, GamePadDPadLeft));
    assert_eq!(cmd.session.phase, Phase::Inspect(false));
    assert_eq!(cmd.session.lenses, 2);
    assert!(press(&mut cmd, GamePadSouth));
    assert!(!press(&mut cmd, GamePadEast));
    assert_eq!(cmd.session.selected, None);
    assert!(press(&mut cmd, GamePadDPadLeft));
    assert_eq!(cmd.key_action(|k| k == GamePadSouth || k == GamePadEast), Some(Action::Cancel));
    assert!(press(&mut cmd, GamePadSouth));
    assert_eq!(cmd.session.selected, None);
    assert!(press(&mut cmd, GamePadDPadRight));
    assert_eq!(cmd.session.selected, Some(true));
    assert!(press(&mut cmd, GamePadEast));
    assert_eq!(cmd.session.phase, Phase::Verdict(true));
    assert!(press(&mut cmd, GamePadEast));
    assert_eq!(cmd.session.phase, Phase::Compare);
    let mut skip = SceCommandAppraisal::default();
    assert!(press(&mut skip, GamePadSouth));
    assert_eq!(skip.session.phase, Phase::Closed);
}

#[test]
fn appraisal_requires_confirmation_and_stops_on_first_mistake() {
    let mut s = Session::default();
    assert!(s.act(Action::Confirm, || false));
    assert_eq!(s.phase, Phase::Study);
    assert!(s.act(Action::Confirm, || true));
    assert!(!s.act(Action::Confirm, || false));
    assert!(s.act(Action::Side(false), || false));
    assert!(!s.act(Action::Browse(2), || false));
    assert!(s.act(Action::Confirm, || false));
    assert_eq!(s.phase, Phase::Verdict(false));
    assert!(!s.act(Action::Side(true), || false));
    assert!(s.act(Action::Confirm, || false));
    assert_eq!(s.phase, Phase::Result(Outcome::Wrong));
    assert_eq!(s.rewards().count(), 0);
}

fn sample_data() -> StatsData {
    test_data_with_items(&ITEMS.map(|(_, id, _, _)| ItemDefinition {
        id,
        ..Default::default()
    }))
}

fn comparing(right: bool) -> Session {
    let mut s = Session::default();
    for _ in 0..2 {
        assert!(s.act(Action::Confirm, || right));
    }
    assert_eq!(s.phase, Phase::Compare);
    s
}

#[test]
fn appraisal_sides_review_and_wraparound_do_not_restart_the_session() {
    for round in 0..5 {
        for right in [false, true] {
            for choice in [false, true] {
                let mut s = comparing(!right);
                assert!(s.act(Action::Browse(round), || right));
                assert!(s.act(Action::Side(choice), || false));
                assert!(s.act(Action::Confirm, || false));
                assert_eq!(s.phase, Phase::Verdict(choice == right));
                assert!(!s.completed[round]);
                assert!(s.act(Action::Confirm, || false));
                if choice == right {
                    assert_eq!(s.round, (round + 1) % 5);
                    assert!(!s.act(Action::Browse(round), || false));
                    assert_eq!(s.rewards().collect::<Vec<_>>(), [6301 + round as u32]);
                } else {
                    assert_eq!(s.phase, Phase::Result(Outcome::Wrong));
                }
            }
        }
    }
}

#[test]
fn appraisal_clock_decrements_only_after_1000ms_then_expires_after_zero() {
    for remaining in 0..=60 {
        for elapsed in [0., 0.999, 1., 1.001, 3.001] {
            let mut s = comparing(false);
            s.seconds = remaining;
            assert!(!s.tick(20.));
            assert_eq!(s.tick(elapsed), elapsed > 1. && remaining == 0);
            assert_eq!(s.seconds, remaining.saturating_sub(u32::from(elapsed > 1.)));
        }
    }
    let mut s = comparing(false);
    assert!(!s.tick(0.));
    assert!(s.act(Action::Lens, || false));
    assert!(!s.tick(1.25));
    assert_eq!(s.seconds, 59);
    assert!(s.act(Action::Cancel, || false));
    assert_eq!(s.lenses, 3);
    for remaining in (0..3).rev() {
        assert!(s.act(Action::Lens, || false));
        assert!(!s.act(Action::Browse(2), || false));
        assert!(s.act(Action::Side(true), || false));
        assert_eq!(s.phase, Phase::Inspect(true));
        assert_eq!(s.lenses, remaining);
        let before = s.seconds;
        assert!(!s.tick(3.));
        assert_eq!(s.seconds, before);
        assert!(s.act(Action::Confirm, || false));
        assert!(!s.tick(0.));
    }
    assert_eq!(s.seconds, 58);
    assert!(!s.act(Action::Lens, || false));
    assert!(s.act(Action::Side(false), || false));
    assert!(s.act(Action::Confirm, || false));
    assert!(!s.tick(4.));
    assert_eq!(s.seconds, 58);
    assert!(s.act(Action::Confirm, || false));
    assert!(!s.tick(0.));
    assert_eq!(s.seconds, 57);
}

#[test]
fn appraisal_every_completed_subset_matches_native_score_and_reward_order() {
    // 0x527704 with zero lenses, indexed by the five completion bits.
    let points = [
        80, 160, 180, 340, 200, 360, 400, 720, 220, 380, 420, 740, 460, 780, 860, 1500, 240, 400,
        440, 760, 480, 800, 880, 1520, 520, 840, 920, 1560, 1000, 1640, 1800, 3080,
    ];
    for (mask, subtotal) in points.into_iter().enumerate() {
        let mut s = comparing(false);
        s.completed = std::array::from_fn(|i| mask & (1 << i) != 0);
        for left in 0..=3 {
            s.lenses = left;
            assert_eq!(s.score(), subtotal + 40 * u32::from(left));
        }
        let expected = (0..5).filter(|&i| mask & (1 << i) != 0).map(|i| 6301 + i);
        assert!(s.rewards().eq(expected));
    }
}

#[test]
fn appraisal_unconfirmed_checkbox_at_timeout_is_not_a_scored_answer() {
    for placement in [false, true] {
        for choice in [None, Some(false), Some(true)] {
            let mut s = comparing(placement);
            s.seconds = 0;
            assert!(!s.tick(0.));
            if let Some(right) = choice {
                assert!(s.act(Action::Side(right), || false));
            }
            assert!(s.tick(1.1));
            assert_eq!(s.phase, Phase::Result(Outcome::Timeout));
            assert_eq!(s.score(), 200);
            assert_eq!(
                s.rewards().count(),
                usize::from(choice.is_some() && !placement)
            );
        }
    }
}

#[test]
fn appraisal_awards_in_catalog_order_once_and_restores_legacy_save_defaults() {
    let data = sample_data();
    let mut state = PersistentState::new("appraisal".into());
    state.add_money(45);
    state.set_scene_name("Q01".into(), "yn02".into());
    assert!(state.grant_world_item(6305, &data));
    let mut legacy = serde_json::to_value(&state).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("appraisal_attempted");
    legacy.as_object_mut().unwrap().remove("appraisal_won");
    let mut state: PersistentState = serde_json::from_value(legacy).unwrap();
    let mut decline = Session::default();
    assert!(decline.apply_story(Action::Cancel, &mut state, &data, || false));
    assert_eq!(decline.phase, Phase::Closed);
    assert!(!state.appraisal_attempted() && !state.appraisal_won());

    let mut s = Session::default();
    assert!(s.apply_story(Action::Confirm, &mut state, &data, || false));
    assert!(state.appraisal_attempted() && !state.appraisal_won());
    assert!(s.act(Action::Browse(4), || false));
    assert!(s.act(Action::Confirm, || true));
    assert_eq!(s.round, 0);
    for i in [4, 2, 0, 3, 1] {
        assert!(s.act(Action::Browse(i), || true));
        assert!(s.act(Action::Side(true), || false));
        assert!(s.act(Action::Confirm, || false));
        assert_eq!(s.phase, Phase::Verdict(true));
        assert!(s.act(Action::Confirm, || false));
    }
    assert_eq!(s.phase, Phase::Result(Outcome::Won));
    assert_eq!(s.score(), 3200);
    assert_eq!(state.inventory().stacks().len(), 1);
    assert!(s.apply_story(Action::Confirm, &mut state, &data, || false));
    assert!(!s.apply_story(Action::Confirm, &mut state, &data, || false));
    assert_eq!(
        state
            .inventory()
            .stacks()
            .iter()
            .map(|stack| (stack.id, stack.count))
            .collect::<Vec<_>>(),
        [(6305, 2), (6301, 1), (6302, 1), (6303, 1), (6304, 1)]
    );
    let path = std::env::temp_dir().join(format!(
        "appraisal-{}-{}.json",
        std::process::id(),
        rand::random::<u64>()
    ));
    state.save_to_path(&path).unwrap();
    let mut loaded = PersistentState::load_from_path("appraisal", &path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(loaded.inventory(), state.inventory());
    assert_eq!(loaded.money(), 45);
    assert!(loaded.appraisal_attempted() && loaded.appraisal_won());
    assert!(!Session::default().apply_story(Action::Confirm, &mut loaded, &data, || false));
    assert!(loaded.appraisal_won());
}

#[test]
fn appraisal_partial_failure_consumes_opportunity_but_keeps_earned_counterfeits() {
    let mut s = comparing(false);
    let data = sample_data();
    let mut state = PersistentState::new("appraisal".into());
    for action in [
        Action::Browse(3),
        Action::Side(false),
        Action::Confirm,
        Action::Confirm,
        Action::Side(true),
        Action::Confirm,
        Action::Confirm,
    ] {
        assert!(s.act(action, || false));
    }
    assert_eq!(s.phase, Phase::Result(Outcome::Wrong));
    assert_eq!(s.score(), 340);
    assert!(s.apply_story(Action::Confirm, &mut state, &data, || false));
    let mut restored: PersistentState =
        serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert!(restored.appraisal_attempted() && !restored.appraisal_won());
    assert_eq!(restored.inventory().quantity(6304), 1);
    assert_eq!(restored.inventory().stacks().len(), 1);
    assert!(!Session::default().apply_story(Action::Confirm, &mut restored, &data, || false));
}

#[test]
fn appraisal_rearm_requires_a_quiet_interval_after_held_or_released_contacts() {
    let mut cmd = SceCommandAppraisal {
        input_rearm: Some(INPUT_RELEASE_TIME),
        ..Default::default()
    };
    for dt in [1. / 30., 1. / 60.] {
        assert!(!cmd.arm_input(true, dt));
        for _ in 0..120 {
            assert!(!cmd.arm_input(true, dt));
        }
        assert!(!cmd.arm_input(false, 2.));
        assert!(!cmd.arm_input(true, dt));
        for _ in 0..12 {
            cmd.arm_input(false, dt);
        }
        assert!(cmd.arm_input(true, dt));
        cmd.input_rearm = Some(INPUT_RELEASE_TIME);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and serial ImGui execution"]
fn shipped_appraisal_q01_loads_all_exhibits_notes_and_ui_phases() {
    let assets = AssetManager::new(
        crate::openpal3::scene::alpha_test_factory(),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    );
    crate::openpal3::ui_art::fixture::install(&assets);
    let sce = sce_load_from_file(assets.vfs(), "/scene/Q01/Q01.sce");
    let code = &sce.procs[&1003].inst;
    for (offset, opcode) in [
        (1383, 104u16),
        (1387, 2),
        (1395, 108),
        (1401, 5),
        (1409, 8),
        (1419, 12),
        (1427, 2),
    ] {
        assert_eq!(code[offset..offset + 2], opcode.to_le_bytes());
    }
    assert_eq!(&code[1399..1401], &[0, 0]);
    assert_eq!(code[1423..1427], 2006u32.to_le_bytes());

    let mut cmd = SceCommandAppraisal {
        preview: Some(CoreScene::create()),
        notes: exhibit_notes(&assets),
        ..Default::default()
    };
    let mut imgui = imgui::Context::create();
    imgui.set_ini_filename(None);
    imgui.io_mut().display_size = [960., 544.];
    imgui.fonts().build_rgba32_texture();
    for (i, (_, _, hint, _)) in ITEMS.iter().enumerate() {
        assert_ne!(cmd.notes[i], *hint);
        cmd.session.round = i;
        for phase in [
            Phase::Prompt,
            Phase::Study,
            Phase::Compare,
            Phase::AimLens,
            Phase::Inspect(false),
            Phase::Inspect(true),
            Phase::Verdict(false),
            Phase::Verdict(true),
            Phase::Result(Outcome::Won),
        ] {
            cmd.session.phase = phase;
            cmd.sync_view(&assets, [960., 544.]);
            let expected = match phase {
                Phase::Compare | Phase::AimLens => 2,
                Phase::Study | Phase::Inspect(_) => 1,
                _ => 0,
            };
            assert_eq!(cmd.models.len(), expected, "pair {i} {phase:?}");
            for ready in [false, true] {
                let ui = imgui.frame();
                assert_eq!(cmd.controls(ui, &assets.stats_data(), ready), (None, false));
                assert!(imgui.render().total_vtx_count > 0);
                assert_eq!(cmd.native_controls(imgui.frame(), &assets, ready), Some((None, false)));
                let draw = imgui.render();
                assert!(draw.total_vtx_count > 0);
                assert!(draw.draw_lists().flat_map(|list| list.commands()).any(|cmd| matches!(cmd,
                    imgui::DrawCmd::Elements {cmd_params, ..} if cmd_params.texture_id.id()>100)));
            }
        }
    }
}

#[test]
#[ignore = "local PAL3_ASSET_PATH"]
fn shipped_appraisal_clicks_start_lens_pick_and_confirmation() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let mut cmd = SceCommandAppraisal::default();
    let mut context = imgui::Context::create();
    context.set_ini_filename(None);
    context.io_mut().display_size = [800., 600.];
    context.fonts().build_rgba32_texture();
    let mut click = |cmd: &mut SceCommandAppraisal, x, y, event| {
        for down in [false, true, false] {
            context.io_mut().mouse_pos = [x, y];
            context.io_mut().mouse_down[0] = down;
            let (choice, _) = cmd.native_controls(context.frame(), &assets, true).unwrap();
            context.render();
            if let Some(choice) = choice {
                assert_eq!(choice, event);
                assert!(!down);
                assert!(cmd.session.act(choice, || false));
            }
        }
    };
    click(&mut cmd, 280., 355., Action::Confirm);
    assert_eq!(cmd.session.phase, Phase::Study);
    click(&mut cmd, 634., 564., Action::Confirm);
    assert_eq!(cmd.session.phase, Phase::Compare);
    click(&mut cmd, 145., 555., Action::Lens);
    assert_eq!(cmd.session.phase, Phase::AimLens);
    click(&mut cmd, 211., 452., Action::Side(false));
    assert_eq!(cmd.session.phase, Phase::Inspect(false));
    assert_eq!(cmd.session.lenses, 2);
    click(&mut cmd, 640., 566., Action::Confirm);
    click(&mut cmd, 211., 452., Action::Side(false));
    click(&mut cmd, 640., 566., Action::Confirm);
    assert_eq!(cmd.session.phase, Phase::Verdict(true));
}
