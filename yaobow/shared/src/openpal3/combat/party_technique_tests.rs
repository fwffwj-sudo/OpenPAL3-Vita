//! GDB-driven 0x4eea70 / 0x4f0360 / 0x4ff5c0 / 0x4fff60 regressions.
use super::*;
use crate::openpal3::combat::commands::AttackMarkers;
use fileformats::pal3::gdb::CombinedActionDefinition;

const ROLES: [u32; 5] = [101, 104, 106, 107, 102];
type TargetProbe = (u32, [i32; 7], [i32; 7], i32, Vec<usize>, Vec<usize>);
type Step = (f32, bool, bool, u8, u8, bool);
type Actor = (i32, i32, i32, u8, u32, i32, i32, u8);
type Effect = (
    u32,
    String,
    u32,
    usize,
    usize,
    Vec<usize>,
    [f32; 3],
    Vec<Step>,
    [Actor; 7],
    f32,
    u32,
    u32,
);

#[derive(Deserialize)]
struct TechniqueOracle {
    conditions: Vec<(u32, usize, [bool; 28])>,
    targets: Vec<TargetProbe>,
    columns: Vec<(usize, String, String, [usize; 2], Option<usize>, i32, bool)>,
    effects: Vec<Effect>,
}

fn load_techniques() -> (StatsData, TechniqueOracle) {
    let bytes = std::fs::read(std::env::var("PAL3_PARTY_TECHNIQUE_ORACLE").unwrap()).unwrap();
    (retail_stats(), serde_json::from_slice(&bytes).unwrap())
}

fn role_slot(role: u32) -> usize {
    ROLES.iter().position(|&r| r == role).unwrap()
}

fn rule(data: &StatsData, id: u32) -> &CombinedActionDefinition {
    data.combined_actions().iter().find(|r| r.id == id).unwrap()
}

fn prepare(b: &mut BattleState, rule: &CombinedActionDefinition) -> usize {
    for (index, &role) in rule
        .roles
        .iter()
        .enumerate()
        .filter(|(_, role)| **role != 0)
    {
        let slot = role_slot(role);
        b.formation_slots[slot] = Some(match rule.formations[index] {
            0 if index == 0 => 6,
            0 => index as u8,
            7 => index as u8 + 1,
            8 => [6, 1, 2, 5][index],
            position => position,
        });
        b.actor_mut_for_test(slot).weapon_subtype = rule.weapons[index];
        if index == 0 {
            continue;
        }
        let status = match rule.conditions[index] {
            -1 => continue,
            26 => 1,
            code => code as usize + 1,
        };
        assert!(b.apply_party_condition(slot, status, true));
        if status == 24 {
            b.actor_mut_for_test(slot).vitals.current.hp = 100;
        } else if status == 25 {
            b.actor_mut_for_test(slot).vitals.enabled = false;
        }
    }
    let source = role_slot(rule.roles[0]);
    assert!(b.party_combined_trigger(source, rule.action, rule));
    source
}

fn clear_raw_flags(b: &mut BattleState, slot: usize) {
    // The PC fixture clears +476..+48f in place. It does not call the
    // revival routine and it preserves the underlying HP/enable values.
    let a = b.actor_mut_for_test(slot);
    a.turn_effects = Default::default();
    a.poison = Default::default();
    a.poison_immune = false;
    a.low_hp_latched = false;
    a.death_condition = false;
    a.vitals.invulnerable = false;
}

fn selected(targets: SpellTargets) -> Vec<usize> {
    match targets {
        SpellTargets::Single(slot) => vec![slot],
        SpellTargets::Group(mask) => (0..ACTOR_SLOTS).filter(|&i| mask[i]).collect(),
    }
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_TECHNIQUE_ORACLE from pal3_party_techniques.py"]
fn pc_party_technique_trigger_and_recipient_masks_match_x86() {
    let (data, oracle) = load_techniques();
    assert_eq!(oracle.conditions.len(), 31);
    assert_eq!(oracle.targets.len(), 6760);
    for (id, index, expected) in oracle.conditions {
        let rule = rule(&data, id);
        for (flag, matches) in expected.into_iter().enumerate() {
            let mut b = state(false);
            let source = prepare(&mut b, rule);
            let slot = role_slot(rule.roles[index]);
            if flag == 27 {
                b.actor_mut_for_test(slot).role_id = Some(ROLES[slot] + 1000);
            } else {
                clear_raw_flags(&mut b, slot);
                if flag != 0 {
                    assert!(b.apply_party_condition(slot, flag, true));
                }
            }
            assert_eq!(
                b.party_combined_trigger(source, rule.action, rule),
                matches,
                "ID {id} role {index} flag {flag}",
            );
        }
    }
    for (id, left, right, anchor, mask, expected) in oracle.targets {
        let mut b = state(false);
        for (i, [hp, on, gone, boss, leaving, hidden, absent]) in [(9, left), (10, right)] {
            let a = b.actor_mut_for_test(i);
            a.vitals.current.hp = hp;
            a.vitals.enabled = on != 0;
            a.vitals.removed = gone != 0;
            a.boss_model = boss != 0;
            a.escaping = leaving != 0;
            if hidden != 0 {
                target(&mut b, i, 1);
            }
            if absent != 0 {
                target(&mut b, i, 7);
            }
        }
        let original = match usize::try_from(anchor) {
            Ok(slot) => SpellTargets::Single(slot),
            Err(_) => SpellTargets::Group(std::array::from_fn(|i| mask.contains(&i))),
        };
        let output = b.party_combined_targets(rule(&data, id), original).unwrap();
        assert_eq!(
            selected(output),
            expected,
            "ID {id} {original:?} {left:?} {right:?}"
        );
    }
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_TECHNIQUE_ORACLE from pal3_party_techniques.py"]
fn pc_party_technique_508_columns_and_replayed_anchors_match_x86() {
    use crate::openpal3::combat::{commands::party_commands::ManualStep, tactics::TacticShortcuts};

    let (data, oracle) = load_techniques();
    assert_eq!(oracle.columns.len(), 528);
    let magic = MagicState::default();
    for (clicked, path, mode, column, expected, ready, held) in oracle.columns {
        let ctx = format!("508 clicked {clicked} {path} {mode}");
        let mut b = state(true);
        b.combinations = data.combined_actions().to_vec();
        assert_eq!(prepare(&mut b, rule(&data, 508)), 0);
        let mut positions = b.formation_slots;
        for i in 5..ACTOR_SLOTS {
            positions[i] = Some((i - 4) as u8);
        }
        let mut patterns = [AttackPattern::Single; ACTOR_SLOTS];
        patterns[0] = AttackPattern::Column;
        b.set_formation(positions, patterns);
        b.actor_mut_for_test(clicked).vitals.current.hp = 100;
        assert_eq!(
            b.attack_mask(0, clicked),
            (1 << column[0]) | (1 << column[1]),
            "{ctx}"
        );
        let mut commands = BattleCommands::new(b);
        commands.set_running(true);
        let shortcut = |commands: &mut BattleCommands, quick| {
            commands.shortcuts(TacticShortcuts {
                clear: false,
                quick,
                repeat: !quick,
            });
            match commands
                .manual_step(0, [true; ACTOR_SLOTS], &magic, &data)
                .unwrap()
            {
                ManualStep::Continue(Some(id)) => id,
                _ => panic!("shortcut failed {ctx}"),
            }
        };
        let mut current = if path == "quick_repeat" {
            shortcut(&mut commands, true)
        } else {
            commands
                .queue_attack_with_markers(0, clicked, AttackMarkers::NATIVE)
                .unwrap()
        };
        if path != "manual" {
            commands.cancel(current).unwrap();
            if path == "forced" {
                commands.restore_session(commands.party_session());
            }
            current = shortcut(&mut commands, false);
        }
        if let Some((which, change)) = mode.split_once('_') {
            let code = match change {
                "hidden" => 1,
                "dead" => 2,
                "removed" => 3,
                "escaping" => 4,
                "dying" => 5,
                "off" => 6,
                "absent" => 7,
                _ => panic!("unknown condition {ctx}"),
            };
            let b = commands.battle_mut_for_test();
            if which != "last" {
                target(b, column[0], code);
            }
            if which != "first" {
                target(b, column[1], code);
            }
        }
        let events = commands.advance_to(0.).unwrap();
        let actual = events.iter().find_map(|&event| match event {
            CommandEvent::Combined {
                original,
                id,
                source: 0,
                spell_id: 508,
            } if original == current => commands.spell_targets(id),
            _ => None,
        });
        assert_eq!(
            actual,
            expected.map(SpellTargets::Single),
            "{ctx} {events:?}"
        );
        let meter = commands.battle().timeline().meter(0).unwrap();
        assert_eq!(
            (meter.ready, meter.held()),
            (ready, held),
            "{ctx} {events:?}"
        );
        assert!(commands.spell_action(current).is_err());
    }
}

fn before_command(b: &mut BattleState, mode: &str) {
    for i in [9, 10] {
        match mode {
            "off" => target(b, i, 6),
            "removed" => target(b, i, 3),
            "no_hp" => target(b, i, 5),
            "hidden" => target(b, i, 1),
            _ => {}
        }
    }
}

fn before_group(b: &mut BattleState, source: usize, dst: usize, mode: &str, sword: bool) {
    if sword {
        let charge = b.actor_mut_for_test(0).magic_sword_charge.as_mut().unwrap();
        assert_eq!(charge.charge, 0.);
        charge.charge = 9.;
    }
    match mode {
        "ordinary" | "busy" | "missing_handle" | "source_late_off" | "off" | "removed"
        | "no_hp" | "hidden" | "target_moving" => {}
        "source_off" | "source_return" => target(b, source, 6),
        "source_removed" => target(b, source, 3),
        "source_hidden" => target(b, source, 1),
        "source_15" => {
            b.apply_party_condition(source, 15, true);
        }
        "source_19" => {
            b.apply_party_condition(source, 19, true);
        }
        "divisors" => {
            for i in 0..5 {
                b.actor_mut_for_test(i).hit_divisor = i as i32 + 2;
            }
        }
        "suppress" => {
            for i in 0..5 {
                b.actor_mut_for_test(i).attributes.attack = 1;
            }
        }
        "replace" => {
            for i in 0..5 {
                b.formation_slots[i] = Some(6);
                b.actor_mut_for_test(i).weapon_subtype = 0;
                clear_raw_flags(b, i);
            }
        }
        "target_off" => target(b, dst, 6),
        "target_removed" => target(b, dst, 3),
        "target_hidden" => target(b, dst, 1),
        "target_guard" => b.actor_mut_for_test(dst).vitals.defending = true,
        "target_dead" => target(b, dst, 2),
        "target_physical" => {
            b.apply_party_condition(dst, 21, true);
        }
        "target_magic" => {
            b.apply_party_condition(dst, 22, true);
        }
        "target_casting" => {
            b.timeline_mut().set_progress(dst, 0, 321, true);
        }
        "target_ready" => {
            b.timeline_mut().set_progress(dst, 0, 11500, true);
        }
        "target_full" => {
            let a = b.actor_mut_for_test(dst);
            a.vitals.current.hp = 10000;
            a.vitals.current.mp = 1000;
        }
        "target_weak" => b.actor_mut_for_test(dst).attributes.defense = 1,
        "target_defense" => b.actor_mut_for_test(dst).attributes.defense = 1200,
        "target_low" => b.actor_mut_for_test(dst).vitals.current.hp = 1,
        _ => b.sword_cultivation = mode.strip_prefix("cultivation_").unwrap().parse().unwrap(),
    }
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_TECHNIQUE_ORACLE from pal3_party_techniques.py"]
fn pc_party_technique_commit_and_hit_frames_match_x86() {
    let (data, oracle) = load_techniques();
    assert_eq!(oracle.effects.len(), 3172);
    let mut hits = 0;
    for (id, mode, seed, source, dst, slots, times, steps, actors, charge, draws, rng) in
        oracle.effects
    {
        let ctx = format!("ID {id} {mode} seed {seed}");
        let sword = id >= 2201;
        let mut b = state(false);
        // Party.setup installs two 701s. The probe clears their boss
        // preference (+244) after 0x4ed250, retaining immunity (+48f).
        for i in [9, 10] {
            b.actor_mut_for_test(i).poison_immune = true;
        }
        b.combinations = data.combined_actions().to_vec();
        let action = if sword {
            let a = b.actor_mut_for_test(0);
            a.magic_sword = true;
            a.magic_sword_charge = Some(MagicSwordCharge {
                spell_id: id,
                gain_per_marker: 10,
                charge: 200.,
            });
            id
        } else {
            let entry = rule(&data, id);
            assert_eq!(prepare(&mut b, entry), source);
            entry.action
        };
        let mut commands = BattleCommands::new(b);
        commands.set_running(true);
        let original = if sword {
            commands
                .queue_party_sword(source, data.magic(id).unwrap())
                .unwrap()
        } else if action == 0 {
            commands
                .queue_attack_with_markers(source, 10, AttackMarkers::NATIVE)
                .unwrap()
        } else {
            let spell = data.magic(action).unwrap();
            let targets = match spell.target_mode {
                // 327 can target any ally. Slot 4 has the #25 flag in
                // 510, so submit the same live ally on both sides.
                1 => SpellTargets::Single(1),
                3 => SpellTargets::Single(10),
                2 | 4 => SpellTargets::Group(commands.battle().manual_spell_targets(spell)),
                _ => unreachable!(),
            };
            commands
                .queue_party_spell(source, spell, 1, targets)
                .unwrap()
        };
        before_command(commands.battle_mut_for_test(), &mode);
        let events = commands.advance_to(0.).unwrap();
        let live = if sword {
            original
        } else {
            events
                .iter()
                .find_map(|&event| match event {
                    CommandEvent::Combined {
                        original: old,
                        id: new,
                        source: src,
                        spell_id,
                    } if old == original && src == source && spell_id == id => Some(new),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{ctx} {events:?}"))
        };
        assert!(
            events.contains(&CommandEvent::SpellReady {
                id: live,
                source,
                spell_id: id
            }),
            "{ctx}"
        );
        assert_eq!(
            selected(commands.spell_targets(live).unwrap()),
            slots,
            "{ctx}"
        );
        commands
            .start_spell_presentation(live, timing(times))
            .unwrap();
        let b = commands.battle_mut_for_test();
        b.rng = CombatRng::new(seed);
        before_group(b, source, dst, &mode, sword);
        let mut rest = [true; ACTOR_SLOTS];
        rest[dst] = mode != "target_moving";
        for (i, (time, idle, handle, start, hit, end)) in steps.into_iter().enumerate() {
            if i == 1 && matches!(mode.as_str(), "source_return" | "source_late_off") {
                commands
                    .battle_mut_for_test()
                    .actor_mut_for_test(source)
                    .vitals
                    .enabled = mode == "source_return";
            }
            let step = commands
                .advance_cast_with_visual(live, time, animation(idle), rest, &data, |_| {
                    sword && handle
                })
                .unwrap_or_else(|err| panic!("{ctx} callback {i} {err:?}"));
            assert_eq!(
                (
                    step.presentation.start_animation,
                    step.effect.is_some(),
                    step.presentation.ended
                ),
                (start != 0, hit != 0, end),
                "{ctx} callback {i}",
            );
            if let Some(report) = step.effect {
                hits += 1;
                assert_eq!(
                    report.targets.iter().map(|h| h.target).collect::<Vec<_>>(),
                    slots,
                    "{ctx}"
                );
            }
        }
        let b = commands.battle();
        let actual = [0, 1, 2, 3, 4, 9, 10].map(|i| {
            let a = b.actor(i).unwrap();
            let (hp, active, flags) = party_cast_tests::snapshot(a);
            let v = a.vitals.current;
            let m = b.timeline().meter(i).unwrap();
            (
                hp,
                v.qi,
                v.mp,
                active,
                flags,
                m.ready,
                m.action,
                u8::from(m.preparing),
            )
        });
        assert_eq!(actual, actors, "{ctx}");
        assert_eq!((b.rng.draws(), b.rng.state()), (draws, rng), "{ctx}");
        if sword {
            assert_eq!(
                b.actor(0).unwrap().magic_sword_charge.unwrap().charge,
                charge,
                "{ctx}"
            );
        }
    }
    assert_eq!(hits, 3172 - 2 * 24 * 3);
}
