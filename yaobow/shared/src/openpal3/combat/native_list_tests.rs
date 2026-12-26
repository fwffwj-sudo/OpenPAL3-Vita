use super::*;
use crate::openpal3::{
    combat::presentation_host::lineup_tests::{hud_context, queued_spell, render, spell_ship},
    states::{
        magic::MagicState,
        persistent_state::{PAL3_APP_NAME, PersistentState},
    },
    ui_art::fixture,
};

#[test]
fn magic_progress_keeps_full_rank_and_cumulative_uses() {
    let mut save = PersistentState::new(PAL3_APP_NAME.into());
    for (id, expected) in [(316, "4/45"), (317, "4/15"), (318, "1/00")] {
        let p = save.magic().progress(3, id).unwrap();
        assert_eq!(rank_uses(p.level + 1, p.uses), expected);
    }
    for _ in 0..256 {
        save.magic_mut().record_cast(3, 316);
    }
    let p = save.magic().progress(3, 316).unwrap();
    assert_eq!(rank_uses(p.level + 1, p.uses), "4/255");
}

#[test]
fn magic_disabled_or_lost_targets_do_not_redirect_confirm() {
    let _lock = super::super::TRIAL_UI
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut ctx = imgui::Context::create();
    ctx.set_ini_filename(None);
    ctx.io_mut().display_size = [1280., 768.];
    ctx.fonts().build_rgba32_texture();
    let row = |id, enabled, selectable| Row {
        id,
        page: 0,
        name: "",
        description: "",
        amount: 6,
        rank: 4,
        uses: 45,
        mask: [true; ACTOR_SLOTS],
        group: true,
        enabled,
        selectable,
    };
    let mut panel = Panel {
        group: "magic",
        tabs: &["water"],
        panel: crate::openpal3::ui_art::Tile {
            id: imgui::TextureId::new(1),
            size: [248., 206.],
            uv: [0., 0., 1., 1.],
        },
        c: Canvas {
            origin: [130., 446.],
            scale: 1.,
        },
        rows: vec![
            row(316, true, true),
            row(317, false, false),
            row(318, true, true),
        ],
        capacity: 5,
        bar_x: 225.,
        arrows: [79., 160.],
        bottom: 175.,
    };
    let mut list = List::default();
    let pad = TrialInput::confirmation(true);
    assert!(
        panel
            .input(ctx.frame(), &mut list, 0, None, &pad, true)
            .is_none()
    );
    ctx.render();
    assert_eq!(list.focus.unwrap().id, 316);
    panel.rows[0].selectable = false;
    assert!(panel.rows[0].enabled);
    assert!(
        panel
            .input(ctx.frame(), &mut list, 0, None, &pad, false)
            .is_none()
    );
    ctx.render();
    assert_eq!(list.focus.unwrap().id, 318);
    for down in [true, false, false] {
        ctx.io_mut().mouse_pos = [210., 553.];
        ctx.io_mut().mouse_down[0] = down;
        assert!(
            panel
                .input(ctx.frame(), &mut list, 0, Some(Hit::Row(317)), &pad, false)
                .is_none()
        );
        ctx.render();
        assert!(list.focus.is_none());
    }
}

#[test]
#[ignore = "uses local PAL3_ASSET_PATH and the real z05 arena"]
fn shipped_magic_book_on_ship() {
    check_ship_book(3, false);
}

#[test]
#[ignore = "uses local PAL3_ASSET_PATH and the real z05 arena"]
fn shipped_skill_book_on_ship() {
    check_ship_book(3, true);
}

#[test]
#[ignore = "uses local PAL3_ASSET_PATH and the real z05 arena"]
fn shipped_skill_sixth_row_stops_before_description() {
    check_ship_book(0, true);
}

fn check_ship_book(source: usize, skill: bool) {
    let _lock = super::super::TRIAL_UI
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    for [w, h] in [[1280., 768.], [960., 544.]] {
        let (mut ctx, font) = hud_context(w);
        ctx.io_mut().display_size = [w, h];
        let (mut host, assets) = spell_ship(w / h, source, skill && source == 3);
        let data = assets.stats_data();
        let mut save = PersistentState::new(PAL3_APP_NAME.into());
        let group = if skill { "skill" } else { "magic" };
        if source == 0 {
            for id in 4101..=4106 {
                assert!(save.magic_mut().learn(0, id, &data));
            }
        } else if skill {
            for id in 4402..=4405 {
                assert!(save.magic_mut().learn(3, id, &data));
            }
        }
        let rows = host
            .commands()
            .battle()
            .party_spell_rows(&data, save.magic(), source, skill);
        if source == 0 {
            assert_eq!(
                rows.iter().map(|r| r.spell.qi_cost).collect::<Vec<_>>(),
                [2, 4, 6, 9, 20, 27]
            );
            assert!(!rows[1].enabled && rows[5].enabled);
        } else if skill {
            assert_eq!(
                rows.iter()
                    .map(|r| (r.spell.id, r.spell.qi_cost, r.enabled))
                    .collect::<Vec<_>>(),
                [
                    (4401, 5, true),
                    (4402, 9, true),
                    (4403, 12, true),
                    (4404, 25, true),
                    (4405, 35, false)
                ]
            );
            assert!(!short_hint(&rows[0].spell.description).is_empty());
        } else {
            assert_eq!(
                rows.iter()
                    .map(|r| (
                        r.spell.id,
                        r.page,
                        r.spell.mp_cost,
                        r.rank,
                        r.uses,
                        r.enabled
                    ))
                    .collect::<Vec<_>>(),
                [
                    (316, 0, 6, 4, 45, true),
                    (317, 0, 8, 4, 15, true),
                    (318, 0, 36, 1, 0, true)
                ]
            );
            assert_eq!(
                short_hint(&rows[0].spell.description)
                    .split_whitespace()
                    .collect::<String>(),
                "全减少精"
            );
        }
        let mut list = List::default();
        let names = std::array::from_fn(|i| format!("slot-{i}"));
        let s = h / 768.;
        let away = [600., 300.];
        let target = std::cell::Cell::new([0.; 2]);
        let mut frame = |list: &mut List,
                         magic: &MagicState,
                         [x, y]: [f32; 2],
                         down,
                         pad: TrialInput,
                         preview: Option<&str>| {
            ctx.io_mut().mouse_pos = [w * 0.1 + (x - 128.) * s, h + (y - 768.) * s];
            ctx.io_mut().mouse_down[0] = down;
            let ui = ctx.frame();
            host.poll_shortcuts(ui, pad.cancel, [false; 3]);
            let before = host.trial_party_action_source();
            host.draw_trial_ui(ui, &names, false, &pad);
            let current = host.trial_party_action_source();
            if current.is_none() || current != before {
                *list = List::default();
            }
            if current.is_some() {
                assert_eq!(current, Some((source, skill)));
                assert!(list.draw(&mut host, &assets, magic, ui, &pad, current != before));
            }
            let ([x0, y0], [x1, y1]) = aim::head(ui, host.arena(), 6).unwrap();
            target.set([
                128. + ((x0 + x1) * 0.5 - w * 0.1) / s,
                768. + ((y0 + y1) * 0.5 - h) / s,
            ]);
            let draw = ctx.render();
            if host.trial_party_action_source().is_some() {
                let drawn = |key: &str| {
                    let id = tile(&assets, key).unwrap().id;
                    draw.draw_lists().flat_map(|l|l.commands()).any(|cmd|
                        matches!(cmd,imgui::DrawCmd::Elements{count,cmd_params:p} if count>0 && p.texture_id==id))
                };
                let origin = |key: &str| {
                    let id = tile(&assets, key).unwrap().id;
                    draw.draw_lists()
                        .find_map(|l| {
                            l.commands().find_map(|cmd| {
                                if let imgui::DrawCmd::Elements { cmd_params: p, .. } = cmd
                                    && p.texture_id == id
                                {
                                    let index =
                                        p.vtx_offset + usize::from(l.idx_buffer()[p.idx_offset]);
                                    return Some(l.vtx_buffer()[index].pos);
                                }
                                None
                            })
                        })
                        .unwrap()
                };
                let panel = format!("control/{group}list/{group}panel");
                let [left, top] = origin(&panel);
                assert!((left - (w * 0.1 + 2. * s)).abs() < 0.01);
                let distance = if skill { 341. } else { 322. };
                assert!((top - (h - distance * s)).abs() < 0.01);
                assert!(!drawn("control/back") && drawn(&panel));
                assert!(drawn("pointer/01"));
                if skill {
                    assert!(drawn("control/skilllist/skill1"));
                    assert!(!drawn("control/magiclist/magicpanel"));
                    for frame in 0..=9 {
                        assert!(!drawn(&format!("control/scrollbar/scrollbar{frame}")));
                    }
                    if preview == Some("idle") {
                        assert!(!drawn("control/itemlist/selpic"));
                    }
                } else {
                    for start in [4, 7] {
                        assert!(
                            (start..start + 3)
                                .any(|i| drawn(&format!("control/scrollbar/scrollbar{i}")))
                        );
                    }
                    assert_eq!(drawn("control/scrollbar/scrollbar0"), list.tab == Some(5));
                    for (index, key) in ["water", "fire", "thunder", "wind", "earth", "double"]
                        .into_iter()
                        .enumerate()
                    {
                        let selected = usize::from(list.tab == Some(index));
                        assert!(drawn(&format!("control/magiclist/{key}{selected}")));
                        assert!(!drawn(&format!("control/magiclist/{key}{}", 1 - selected)));
                    }
                }
            }
            if let Some(name) = preview {
                fixture::capture(&format!("{group}-hud-{name}"), draw, &font);
                if std::env::var_os("PAL3_UI_PREVIEW").is_some() {
                    fixture::capture_on(
                        &format!("{group}-battle-{name}"),
                        draw,
                        &font,
                        render(host.arena(), w as u32, h as u32, 0),
                    );
                }
            }
            let vitals = &host.commands().battle().actor(source).unwrap().vitals;
            assert_eq!(
                (vitals.current.mp, vitals.current.qi),
                if source == 0 { (61, 36) } else { (90, 33) }
            );
            queued_spell(&host, source)
        };
        macro_rules! click {
            ($x:expr, $y:expr) => {
                for down in [false, true, false] {
                    assert_eq!(
                        frame(
                            &mut list,
                            save.magic(),
                            [$x, $y],
                            down,
                            TrialInput::default(),
                            None
                        ),
                        None
                    );
                }
            };
        }
        macro_rules! pad {
            ($($field:ident: $value:expr),*) => {
                assert_eq!(frame(&mut list,save.magic(),away,false,TrialInput { $($field: $value,)* ..Default::default() },None),None)
            }
        }
        if source == 0 {
            click!(213., 517.);
            assert_eq!(
                frame(
                    &mut list,
                    save.magic(),
                    [213., 517.],
                    false,
                    TrialInput::default(),
                    None
                ),
                None
            );
            assert!(!list.highlight);
            assert_eq!(
                frame(
                    &mut list,
                    save.magic(),
                    away,
                    false,
                    TrialInput::default(),
                    Some("six")
                ),
                None
            );
            assert_eq!(list.focus.unwrap().id, 4101);
            pad!(page:1,target_step:1,confirm:true);
            assert_eq!(list.focus.unwrap().id, 4103);
            click!(186., 535.);
            assert!(list.focus.is_none());
            pad!();
            assert!(!list.highlight && list.focus.is_none());
            // Row 6 ends at y=620. A release in the hint, or pressing
            // the hint and releasing in the row, must never cast 4106.
            for (y, down) in [(619., true), (624., false), (624., true), (619., false)] {
                assert_eq!(
                    frame(
                        &mut list,
                        save.magic(),
                        [192., y],
                        down,
                        TrialInput::default(),
                        None
                    ),
                    None
                );
            }
            click!(192., 629.);
            click!(352., 621.5);
            click!(354., 619.);
            for down in [false, true] {
                assert_eq!(
                    frame(
                        &mut list,
                        save.magic(),
                        [348., 619.],
                        down,
                        TrialInput::default(),
                        None
                    ),
                    None
                );
            }
            let mut enemies = [false; ACTOR_SLOTS];
            enemies[5] = true;
            enemies[6] = true;
            let order = Some((4106, SpellTargets::Group(enemies)));
            assert_eq!(
                frame(
                    &mut list,
                    save.magic(),
                    [348., 619.],
                    false,
                    TrialInput::default(),
                    None
                ),
                order
            );
            assert_eq!(
                frame(
                    &mut list,
                    save.magic(),
                    away,
                    false,
                    TrialInput::default(),
                    None
                ),
                order
            );
            continue;
        }
        if skill {
            // Third portrait's wheel, then a fixed, independent six-cell list.
            click!(616., 517.);
            assert_eq!(list.focus.unwrap().id, 4401);
            assert!(!list.highlight);
            assert_eq!(
                frame(
                    &mut list,
                    save.magic(),
                    away,
                    false,
                    TrialInput::default(),
                    Some("idle")
                ),
                None
            );
            pad!(confirm:true);
            assert!(list.highlight);
            pad!(page:-1,target_step:-1,confirm:true);
            assert_eq!(list.focus.unwrap().id, 4404);
            pad!(page:1,target_step:1,confirm:true);
            assert_eq!(list.focus.unwrap().id, 4401);
            pad!(page:1,target_step:1,confirm:true);
            assert_eq!(list.focus.unwrap().id, 4402);
            click!(340., 591.);
            assert!(list.focus.is_none());
            pad!();
            assert!(!list.highlight && list.focus.is_none());
            pad!(cancel:true);
            assert!(list.tab.is_none());
            click!(616., 517.);
            click!(340., 535.);
            assert_eq!(list.focus.unwrap().id, 4402);
            pad!(target_step:1,confirm:true);
            assert_eq!(list.focus.unwrap().target, Some(6));
            assert_eq!(
                frame(
                    &mut list,
                    save.magic(),
                    away,
                    false,
                    TrialInput::default(),
                    Some("target")
                ),
                None
            );
        } else {
            click!(561., 572.);
            assert_eq!(list.focus.unwrap().id, 316);
            assert_eq!(
                frame(
                    &mut list,
                    save.magic(),
                    away,
                    false,
                    TrialInput::default(),
                    Some("water")
                ),
                None
            );
            click!(215., 490.);
            assert!(list.tab == Some(1) && list.focus.is_none());
            pad!(confirm:true);
            pad!(page:-1,target_step:-1,confirm:true);
            assert_eq!(list.focus.unwrap().id, 316);
            pad!(target_step:1,confirm:true);
            assert_eq!(list.focus.unwrap().id, 317);
            pad!(cancel:true);
            assert!(list.tab.is_none());
            for id in [311, 326, 327, 328, 329, 330, 331, 332] {
                assert!(save.magic_mut().learn(3, id, &data));
            }
            click!(561., 572.);
            pad!(page:-1,target_step:-1,confirm:true);
            assert_eq!(list.tab, Some(5));
            click!(361., 613.);
            assert_eq!(list.offset, 1);
            pad!(page:1,target_step:1,confirm:true);
            assert_eq!(list.offset, 2);
            pad!(page:1,target_step:1,confirm:true);
            assert_eq!(list.focus.unwrap().id, 316);
            pad!(page:1,target_step:1,confirm:true);
            assert_eq!(list.tab, Some(2));
            assert_eq!(list.focus.unwrap().target, Some(5));
            pad!(target_step:1,confirm:true);
            assert_eq!(list.focus.unwrap().target, Some(6));
            assert_eq!(
                frame(
                    &mut list,
                    save.magic(),
                    away,
                    false,
                    TrialInput::default(),
                    Some("thunder")
                ),
                None
            );
        }
        let order = Some((if skill { 4402 } else { 311 }, SpellTargets::Single(6)));
        let selected = if w == 960. {
            for down in [false, true] {
                assert_eq!(
                    frame(
                        &mut list,
                        save.magic(),
                        target.get(),
                        down,
                        TrialInput::default(),
                        None
                    ),
                    None
                );
            }
            frame(
                &mut list,
                save.magic(),
                target.get(),
                false,
                TrialInput::default(),
                None,
            )
        } else {
            frame(
                &mut list,
                save.magic(),
                away,
                false,
                TrialInput::confirmation(true),
                None,
            )
        };
        assert_eq!(selected, order);
        assert_eq!(
            frame(
                &mut list,
                save.magic(),
                away,
                false,
                TrialInput::default(),
                None
            ),
            order
        );
        assert!(list.tab.is_none());
    }
}
