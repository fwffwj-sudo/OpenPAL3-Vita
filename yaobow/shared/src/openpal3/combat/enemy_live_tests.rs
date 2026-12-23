//! Every enemy normal attack and authored spell through the actual actor and
//! group drivers. Only the order is supplied directly. No animation key,
//! group release or effect time is injected.
use super::*;
use crate::openpal3::combat::{cast_effects::CastEffects, magic::SpellTargets};
use std::collections::BTreeMap;

const SOURCE: usize = 10;

fn fixture(
    assets: &Rc<AssetManager>,
    row: &Value,
    scale: f32,
) -> Result<Box<BattlePresentationHost>> {
    let data = assets.stats_data();
    let role = row["role"].as_u64().unwrap() as u32;
    let spell = row["spell"].as_u64().unwrap() as u32;
    let seed = row["seed"].as_u64().unwrap() as u32;
    let mut formation = [None; ACTOR_SLOTS];
    formation[0] = Some(3);
    formation[5] = (spell != 7710).then_some(1);
    formation[SOURCE] = Some(6);
    let (mut enemy, pattern, profile) = BattleSetup::build_enemy(&data, role).unwrap();
    assert_eq!(row["weapon"], enemy.normal_attack);
    if row["raised"] != 0 {
        // Only 704/212, 7326/259 and 7404/228 exceed their normal MP cap.
        let cost = data.magic(spell).unwrap().mp_cost;
        assert!(enemy.vitals.maximum.mp < cost);
        assert_eq!(row["raised"], cost);
        enemy.vitals.current.mp = cost;
    }
    let mut host = party_host(assets, formation, |actors| {
        actors[0] = Some(PhysicalActor::new(
            20,
            Attributes {
                hp: 10000,
                qi: 100,
                mp: 500,
                attack: 500,
                defense: 0,
                speed: 8,
                luck: 1,
                ..Default::default()
            },
            Resources {
                hp: 10000,
                qi: 100,
                mp: 500,
            },
        ));
        if formation[5].is_some() {
            actors[5] = Some(BattleSetup::build_enemy(&data, 706).unwrap().0);
        }
        actors[SOURCE] = Some(enemy);
    });
    let actors = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
    let mut battle = BattleState::new(actors, Opening::EnemiesReady, seed, 0);
    let mut patterns = [AttackPattern::Single; ACTOR_SLOTS];
    patterns[SOURCE] = pattern;
    battle.set_formation(formation, patterns);
    battle.set_arena_element(0);
    for (item, count) in [(6201, 7), (6001, 8), (6002, 9), (6224, 10)] {
        battle.item_bag.receive(item, count, &data);
    }
    battle.seed_decision_for_test(seed);
    if let Some(problem) = battle.compare_enemy_units(&row["before"]) {
        bail!("initial units {problem}");
    }
    let timeline = battle.timeline_mut();
    timeline.enable_patch_precision();
    let starts = ArenaConfig::load(assets)?.rest_positions(&formation)?;
    for (slot, pc) in (0..ACTOR_SLOTS)
        .filter(|&i| formation[i].is_some())
        .zip(row["initial"].as_array().unwrap())
    {
        timeline.set_progress(slot, pc["meter"][0].as_i64().unwrap() as i32, 0, false);
        timeline.hold_actor(slot, slot != SOURCE);
        let start = starts[slot].unwrap();
        let expected = at(&pc["pos"]);
        assert!(
            distance(start, expected) < 0.001,
            "{slot}: {start:?} vs {expected:?}"
        );
        host.actor_clock.reset(slot);
        host.arena.rest_positions[slot] = Some(start);
        host.arena
            .actor(slot)
            .unwrap()
            .transform()
            .borrow_mut()
            .set_position(&start);
    }
    host.commands = BattleCommands::new(battle);
    host.commands.set_running(true);
    host.set_max_rounds(99);
    host.time = 0.;
    host.elapsed = 0.;
    host.cast_effects = CastEffects::new(0.);
    host.cast_effects.set_world_scale_for_test(scale);
    let action = if spell == 0 {
        host.commands
            .queue_attack_with_markers(SOURCE, 0, AttackMarkers::NATIVE)
    } else {
        let targets = match data.magic(spell).unwrap().target_mode {
            1 => SpellTargets::Single(if spell == 7710 { SOURCE } else { 5 }),
            2 => SpellTargets::Group(std::array::from_fn(|k| k >= 5 && formation[k].is_some())),
            3 => SpellTargets::Single(0),
            4 => SpellTargets::Group(std::array::from_fn(|k| k == 0)),
            _ => unreachable!(),
        };
        host.commands
            .queue_enemy_spell(SOURCE, &profile, spell, targets, &data)
    };
    host.queued[SOURCE] = Some(action.map_err(|e| anyhow::anyhow!("dispatch {e:?}"))?);
    Ok(host)
}

fn run_order(
    assets: &Rc<AssetManager>,
    row: &Value,
    clips: &Value,
    dt: f64,
    scale: f32,
) -> Result<BTreeMap<&'static str, String>> {
    let mut host = fixture(assets, row, scale)?;
    // pal3_enemy_live uses zero handles. pal3_enemy_action restores the
    // original managers and observes the model override byte directly.
    let action = row["ownership"].as_array();
    if action.is_none()
        && matches!(
            row["spell"].as_u64(),
            Some(7701 | 7703 | 7705..=7709 | 7712)
        )
    {
        host.trial_assets = None;
    }
    let actor = RoleController::get_role_controller(host.arena.actor(SOURCE).unwrap()).unwrap();
    let mut terminal = BattleTerminal::new(BattleSettings {
        max_rounds: 99,
        ..Default::default()
    });
    let magic = MagicState::default();
    let frames = row["frames"].as_array().unwrap();
    let mut differences = BTreeMap::new();
    let mut samples = Vec::new();
    let effect = row["first"]["effect"].as_u64().unwrap() as usize;
    for (index, pc) in frames.iter().enumerate() {
        let n = index + 1;
        let step = if terminal.phase() == TerminalPhase::Fighting {
            let step = host
                .advance_trial(dt, &mut terminal, &magic)
                .with_context(|| format!("F{n}"))?;
            if step.selected_ending {
                // 259 writes the only player's HP to zero without a normal hit.
                assert_eq!(row["spell"], 259);
                assert_eq!(terminal.phase(), TerminalPhase::Defeat);
                host.begin_ending(assets, &terminal, None, EndingMusicState::default())?;
                host.advance_trial_ending_precise(true, dt, EndingUiInput::default(), false)?
            } else {
                step
            }
        } else {
            host.advance_trial_ending_precise(false, dt, EndingUiInput::default(), false)?
        };
        if let Some(reason) = host.blocked() {
            bail!("F{n} blocked {reason}");
        }
        let hits = step
            .melees
            .iter()
            .map(|(_, melee)| melee.hits.len())
            .sum::<usize>()
            + step
                .casts
                .iter()
                .filter(|(_, cast)| cast.callback.as_ref().is_some_and(|cb| cb.effect.is_some()))
                .count();
        samples.extend(std::iter::repeat_n(n, hits));
        host.update_models_precise(dt);
        let b = host.commands.battle();
        let meter = b.timeline().meter(SOURCE).unwrap();
        let source = b.actor(SOURCE).unwrap().vitals.current;
        let ordered = host.queued[SOURCE].is_some()
            || host.casts[SOURCE].is_some()
            || host.melees[SOURCE].is_some()
            || host.melee_tails[SOURCE].is_some();
        let name = actor.inner::<RoleController>().active_animation_name();
        let clip = pc[2].as_str().unwrap();
        let length = clips[clip]["length"].as_u64().unwrap();
        macro_rules! check {
            ($kind:literal, $actual:expr, $expected:expr) => {{
                let (actual, expected) = ($actual, $expected);
                if actual != expected {
                    differences
                        .entry($kind)
                        .or_insert_with(|| format!("F{n} PC {expected:?} Rust {actual:?}"));
                }
            }};
        }
        let number = |i: usize| pc[i].as_i64().unwrap() as i32;
        check!("meter", [meter.ready, meter.action], [number(0), number(1)]);
        check!("clip", name.as_str(), clip);
        check!(
            "tick",
            u64::from(host.actor_clock.ticks(SOURCE)),
            pc[3].as_u64().unwrap() % length
        );
        check!("idle", host.actor_idle()[SOURCE], number(5) == 0);
        if let Some(owners) = action {
            let entry = owners
                .iter()
                .rev()
                .find(|v| v[0].as_u64().unwrap() <= n as u64)
                .unwrap();
            check!(
                "ownership",
                host.actor_clock.has_action(SOURCE),
                entry[1] == 1
            );
        }
        check!(
            "values",
            [source.hp, source.mp, b.actor(0).unwrap().vitals.current.hp],
            [number(6), number(7), number(8)]
        );
        check!(
            "rng",
            [b.rng().draws(), b.rng().state()],
            [number(9) as u32, number(10) as u32]
        );
        check!("ordered", ordered, n < frames.len());
        if n == effect
            && let Some(note) = b.compare_enemy_units(&row["first"]["applied"])
        {
            differences.insert("effect units", note);
        }
    }
    if samples != [effect] {
        differences.insert("callbacks", format!("PC [{effect}] Rust {samples:?}"));
    }
    if let Some(note) = host.commands.battle().compare_enemy_units(&row["final"]) {
        differences.insert("final units", note);
    }
    Ok(differences)
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from pal3_enemy_action.py"]
fn pc_boss_action_handoffs() -> Result<()> {
    let root = PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE")?);
    let rows: Value = serde_json::from_slice(&std::fs::read(root.join("boss_actions.json"))?)?;
    let assets = assets();
    let mut differences = BTreeMap::new();
    let cases = rows["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 8);
    for row in cases {
        let role = row["role"].to_string();
        let result = run_order(
            &assets,
            row,
            &rows["clips"][&role],
            f64::from(1.0f32 / 30.),
            3.,
        )?;
        if !result.is_empty() {
            differences.insert(row["spell"].to_string(), result);
        }
    }
    assert!(differences.is_empty(), "{differences:?}");
    Ok(())
}

fn compare(hz: u32, scale: u32, expected: usize) {
    let path = PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap());
    let read = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(path.join(name)).unwrap()).unwrap()
    };
    let rows = read(&format!("enemy_live_{hz}_{scale}.json"));
    let clips = read("clips.json");
    let dt = f64::from(1.0f32 / hz as f32);
    assert_eq!(rows["hz"], hz);
    assert_eq!(rows["scale"], scale);
    assert_eq!(rows["dt"].as_f64().unwrap() as f32, dt as f32);
    let cases = rows["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 428);
    let assets = assets();
    let mut count = 0;
    let mut failures = BTreeMap::new();
    let mut bad = 0;
    for row in cases {
        let role = row["role"].to_string();
        count += row["frames"].as_array().unwrap().len();
        let diff = run_order(&assets, row, &clips[&role], dt, scale as f32)
            .unwrap_or_else(|e| BTreeMap::from([("error", format!("{e:#}"))]));
        bad += usize::from(!diff.is_empty());
        for (kind, note) in diff {
            let n = failures.entry(kind).or_insert(0usize);
            if *n < 5 {
                eprintln!("{hz}Hz x{scale} {role}/{} {kind} {note}", row["spell"]);
            }
            *n += 1;
        }
    }
    assert_eq!(count, expected);
    eprintln!("{hz}Hz x{scale} 428 enemy actions {count} frames, {bad} rows differed");
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE, reaction and live probes"]
fn native_enemy_live_30_3() {
    compare(30, 3, 16607);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE, reaction and live probes"]
fn native_enemy_live_60_3() {
    compare(60, 3, 31041);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE, reaction and live probes"]
fn native_enemy_live_30_1() {
    compare(30, 1, 45483);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE, reaction and live probes"]
fn native_enemy_live_60_1() {
    compare(60, 1, 88779);
}

fn weapon_fixture(
    assets: &Rc<AssetManager>,
    row: &Value,
    source: usize,
    scale: f32,
) -> Result<Box<BattlePresentationHost>> {
    use crate::openpal3::combat::{CombatRng, sword::MagicSwordCharge};

    if source == SOURCE {
        let mut enemy = row.clone();
        for (key, value) in [("spell", 0), ("seed", 2), ("raised", 0)] {
            enemy[key] = value.into();
        }
        return fixture(assets, &enemy, scale);
    }
    // Preserve the actual entry-time equipment effects. Only the base
    // scalar values are replaced to match the controlled PC party block.
    let data = assets.stats_data();
    let weapon = row["weapon"].as_u64().unwrap() as u32;
    let member = source as i32;
    let mut world = PersistentState::new("OpenPAL3".into());
    world.party_mut().set_in_team(member, true);
    for slot in 0..6 {
        let item = (slot == 5).then_some(weapon);
        world.stats_mut().set_equipment(member, slot, item, &data);
    }
    let duel = row["duel"] == true;
    let opponent = if duel {
        row["role"].as_u64().unwrap() as u32
    } else {
        7301
    };
    let setup = BattleSetup::new(
        world.party(),
        world.stats(),
        &data,
        [Some(706), None, None, None, None, Some(opponent)],
        Opening::PartyReady,
        CombatRng::new(1),
        0,
    )
    .unwrap();
    let mut actor = setup.battle.actor(source).unwrap().clone();
    assert_eq!(row["subtype"], actor.weapon_subtype);
    assert_eq!(row["divisor"], actor.hit_divisor);
    let scalar = PhysicalActor::new(
        20,
        Attributes {
            hp: 10000,
            qi: 100,
            mp: 500,
            attack: 500,
            defense: 0,
            speed: 8,
            luck: 1,
            ..Default::default()
        },
        Resources {
            hp: 10000,
            qi: 100,
            mp: 500,
        },
    );
    actor.level = scalar.level;
    actor.attributes = scalar.attributes;
    actor.vitals = scalar.vitals;
    if actor.magic_sword {
        actor.magic_sword_charge = Some(MagicSwordCharge::new(2224, 10));
    }
    let mut formation = [None; ACTOR_SLOTS];
    formation[source] = Some(3);
    let reserve = row["other"].as_u64().map(|slot| slot as usize);
    if let Some(slot) = reserve {
        formation[slot] = Some(5);
    }
    formation[5] = Some(1);
    formation[10] = Some(6);
    let mut host = party_host(assets, formation, |actors| {
        if let Some(slot) = reserve {
            actors[slot] = Some(actor.clone());
        }
        actors[source] = Some(actor);
        actors[5] = setup.battle.actor(5).cloned();
        let mut enemy = setup.battle.actor(10).unwrap().clone();
        enemy.vitals.current.hp = 10000;
        enemy.vitals.maximum.hp = 10000;
        actors[10] = Some(enemy);
    });
    let actors = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
    let mut battle = BattleState::new(actors, Opening::PartyReady, 2, 0);
    battle.set_formation(
        formation,
        std::array::from_fn(|i| setup.battle.weapon_pattern_for_test(i)),
    );
    battle.set_arena_element(0);
    battle.seed_decision_for_test(2);
    if let Some(problem) = battle.compare_enemy_units(&row["before"]) {
        bail!("initial units {problem}");
    }
    let timeline = battle.timeline_mut();
    timeline.enable_patch_precision();
    let starts = ArenaConfig::load(assets)?.rest_positions(&formation)?;
    for (index, slot) in [source, 5, 10].into_iter().enumerate() {
        let start_ready = !duel && slot == source;
        timeline.set_progress(slot, if start_ready { 11500 } else { 0 }, 0, false);
        timeline.hold_actor(slot, !start_ready);
        let start = starts[slot].unwrap();
        let expected = at(&row["initial"][index]["pos"]);
        assert!(
            distance(start, expected) < 0.001,
            "{slot}: {start:?} vs {expected:?}"
        );
        host.actor_clock.reset(slot);
        host.arena.rest_positions[slot] = Some(start);
        host.arena
            .actor(slot)
            .unwrap()
            .transform()
            .borrow_mut()
            .set_position(&start);
    }
    if let Some(slot) = reserve {
        timeline.set_progress(slot, 0, 0, false);
        timeline.hold_actor(slot, true);
        host.actor_clock.reset(slot);
    }
    host.commands = BattleCommands::new(battle);
    host.commands.set_running(true);
    host.set_max_rounds(99);
    host.time = 0.;
    host.elapsed = 0.;
    host.cast_effects = CastEffects::new(0.);
    host.cast_effects.set_world_scale_for_test(scale);
    if duel {
        return Ok(host);
    }
    let action = host
        .commands
        .queue_attack_with_markers(source, 10, AttackMarkers::NATIVE)
        .map_err(|e| anyhow::anyhow!("dispatch {e:?}"))?;
    host.queued[source] = Some(action);
    Ok(host)
}

fn weapon_order(assets: &Rc<AssetManager>, row: &Value) -> Result<BTreeMap<&'static str, String>> {
    let source = row["source"].as_u64().unwrap() as usize;
    let scale = row["scale"].as_f64().unwrap() as f32;
    let mut host = weapon_fixture(assets, row, source, scale)?;
    let entity = host.arena.actor(source).unwrap();
    let actor = RoleController::get_role_controller(entity.clone()).unwrap();
    let mut terminal = BattleTerminal::new(BattleSettings {
        max_rounds: 99,
        ..Default::default()
    });
    let magic = MagicState::default();
    let frames = row["frames"].as_array().unwrap();
    let hits = row["hits"].as_array().unwrap();
    let targets: Vec<usize> = serde_json::from_value(row["targets"].clone())?;
    let damage: Vec<usize> = serde_json::from_value(row["damage"].clone())?;
    let mut differences = BTreeMap::new();
    for (index, pc) in frames.iter().enumerate() {
        let n = index + 1;
        let interval = if row["jump"] == n {
            &row["interval"]
        } else {
            &row["dt"]
        };
        let dt = f64::from(interval.as_f64().unwrap() as f32);
        if damage.contains(&n) {
            host.commands
                .battle_mut_for_test()
                .inject_melee_damage(source);
        }
        let step = host
            .advance_trial(dt, &mut terminal, &magic)
            .with_context(|| format!("F{n}"))?;
        if let Some(reason) = host.blocked() {
            bail!("F{n} blocked {reason}");
        }
        if step.selected_ending {
            bail!("F{n} unexpected ending");
        }
        host.update_models_precise(dt);
        let b = host.commands.battle();
        let meter = b.timeline().meter(source).unwrap();
        let ordered = host.queued[source].is_some()
            || host.melees[source].is_some()
            || host.melee_tails[source].is_some();
        let name = actor.inner::<RoleController>().active_animation_name();
        let clip = pc[2].as_str().unwrap();
        let length = pc[4].as_u64().unwrap();
        macro_rules! check {
            ($kind:literal, $actual:expr, $expected:expr) => {{
                let (actual, expected) = ($actual, $expected);
                if actual != expected {
                    differences
                        .entry($kind)
                        .or_insert_with(|| format!("F{n} PC {expected:?} Rust {actual:?}"));
                }
            }};
        }
        let number = |i: usize| pc[i].as_i64().unwrap() as i32;
        let emitted = step
            .melees
            .iter()
            .flat_map(|(_, melee)| melee.hits.iter())
            .map(|hit| hit.target)
            .collect::<Vec<_>>();
        let packet = hits.iter().find(|hit| hit[0] == n);
        let count = packet.map_or(0, |hit| hit[1].as_u64().unwrap() as usize);
        check!("callbacks", emitted, targets.repeat(count));
        check!("meter", [meter.ready, meter.action], [number(0), number(1)]);
        check!("clip", name.as_str(), clip);
        check!(
            "tick",
            u64::from(host.actor_clock.ticks(source)),
            pc[3].as_u64().unwrap() % length
        );
        check!("idle", host.actor_idle()[source], number(6) == 0);
        let hp = [if source < 5 { source } else { 0 }, 5, 10]
            .map(|i| b.actor(i).unwrap().vitals.current.hp);
        let expected_hp = [0, 1, 2].map(|i: usize| pc[7][i].as_i64().unwrap() as i32);
        check!("hp", hp, expected_hp);
        check!(
            "rng",
            [b.rng().draws(), b.rng().state()],
            [number(8) as u32, number(9) as u32]
        );
        check!(
            "charge",
            b.actor(source)
                .unwrap()
                .magic_sword_charge
                .map_or(0, |state| state.charge.to_bits()),
            number(10) as u32
        );
        check!("ordered", ordered, n < frames.len());
        let pos = entity.transform().borrow().position();
        let expected = at(&pc[11]);
        if distance(pos, expected) > 0.002 {
            differences
                .entry("position")
                .or_insert_with(|| format!("F{n} PC {expected:?} Rust {pos:?}"));
        }
        if let Some(hit) = packet
            && let Some(note) = b.compare_enemy_units(&hit[2])
        {
            differences
                .entry("effect units")
                .or_insert_with(|| format!("F{n} {note}"));
        }
    }
    if let Some(note) = host.commands.battle().compare_enemy_units(&row["final"]) {
        differences.insert("final units", note);
    }
    Ok(differences)
}

fn opposed_orders(
    assets: &Rc<AssetManager>,
    row: &Value,
) -> Result<BTreeMap<&'static str, String>> {
    let source = row["source"].as_u64().unwrap() as usize;
    let duel = row["duel"] == true;
    let target = if duel {
        10
    } else {
        row["target"].as_u64().unwrap() as usize
    };
    let scale = row["scale"].as_f64().unwrap() as f32;
    let mut host = weapon_fixture(assets, row, source, scale)?;
    let battle = host.commands.battle_mut_for_test();
    let seed = row["seed"].as_u64().unwrap() as u32;
    let mut starts: Vec<(usize, usize, usize)> = vec![];
    let mut expected_hits: Vec<(usize, usize, Vec<usize>)> = vec![];
    let mut retire = None;
    if duel {
        battle.actor_mut_for_test(source).vitals.current.hp = row["hp"][0].as_i64().unwrap() as i32;
        battle.actor_mut_for_test(target).vitals.current.hp = row["hp"][1].as_i64().unwrap() as i32;
        battle.actor_mut_for_test(target).attributes.attack = 250;
        battle.seed_decision_for_test(seed);
        starts = serde_json::from_value(row["starts"].clone())?;
        expected_hits = serde_json::from_value(row["packets"].clone())?;
    } else {
        battle.configure_melee_defense(
            source,
            target,
            row["hp"].as_i64().unwrap() as i32,
            row["defense"].as_str().unwrap(),
            seed,
        );
        retire = Some(row["first"]["retire"].as_u64().unwrap() as usize);
        let hits: Vec<(usize, usize)> = serde_json::from_value(row["hits"].clone())?;
        let targets: Vec<usize> = serde_json::from_value(row["targets"].clone())?;
        for (frame, count) in hits {
            expected_hits.push((frame, source, targets.repeat(count)));
        }
    }
    let mut terminal = BattleTerminal::new(BattleSettings {
        max_rounds: 99,
        ..Default::default()
    });
    let magic = MagicState::default();
    let dt = f64::from(row["dt"].as_f64().unwrap() as f32);
    let frames = row["frames"].as_array().unwrap();
    let changes: Vec<(usize, usize, i32, u8, usize)> =
        serde_json::from_value(row["changes"].clone())?;
    let mut differences = BTreeMap::new();
    let mut packets = Vec::new();
    for (index, pc) in frames.iter().enumerate() {
        let n = index + 1;
        for &(_, from, to) in starts.iter().filter(|s| s.0 == n) {
            let timeline = host.commands.battle_mut_for_test().timeline_mut();
            timeline.set_progress(from, 11500, 0, false);
            timeline.hold_actor(from, false);
            let id = host
                .commands
                .queue_attack_with_markers(from, to, AttackMarkers::NATIVE)
                .map_err(|e| anyhow::anyhow!("F{n} order {from}->{to} failed {e:?}"))?;
            host.queued[from] = Some(id);
        }
        if retire == Some(n - 1) {
            host.commands
                .battle_mut_for_test()
                .timeline_mut()
                .hold_actor(5, false);
        }
        let step = host
            .advance_trial(dt, &mut terminal, &magic)
            .with_context(|| format!("F{n}"))?;
        if let Some(reason) = host.blocked() {
            bail!("F{n} blocked {reason}");
        }
        if step.selected_ending {
            bail!("F{n} unexpected ending");
        }
        host.update_models_precise(dt);
        let b = host.commands.battle();
        let ordered = |slot: usize| {
            host.queued[slot].is_some()
                || host.melees[slot].is_some()
                || host.melee_tails[slot].is_some()
        };
        macro_rules! check {
            ($kind:literal, $actual:expr, $expected:expr) => {{
                let (actual, expected) = ($actual, $expected);
                if actual != expected {
                    differences
                        .entry($kind)
                        .or_insert_with(|| format!("F{n} PC {expected:?} Rust {actual:?}"));
                }
            }};
        }
        let mut emitted = Vec::new();
        for (from, melee) in &step.melees {
            for hit in &melee.hits {
                emitted.push((*from, hit.target));
                if let Some(slot) = hit.recipient {
                    packets.push((
                        n,
                        slot,
                        hit.hp_delta,
                        u8::from(!hit.reflected),
                        if hit.reflected { hit.target } else { *from },
                    ));
                }
            }
        }
        let expected = expected_hits
            .iter()
            .filter(|s| s.0 == n)
            .flat_map(|(_, from, targets)| targets.iter().map(|&to| (*from, to)))
            .collect::<Vec<_>>();
        check!("callbacks", emitted, expected);
        if let Some(end) = retire {
            check!("ordered", ordered(source), n < end);
            check!(
                "other meter",
                b.timeline().meter(5).unwrap().ready,
                pc[2].as_i64().unwrap() as i32
            );
        } else {
            for who in [source, target] {
                let active = pc[6].as_array().unwrap().iter().any(|v| *v == who);
                check!("ordered", (who, ordered(who)), (who, active));
            }
        }
        check!(
            "rng",
            [b.rng().draws(), b.rng().state()],
            [3, 4].map(|k: usize| pc[k].as_u64().unwrap() as u32)
        );
        let other_hp = if duel { &pc[2] } else { &pc[6] };
        check!(
            "other hp",
            b.actor(5).unwrap().vitals.current.hp,
            other_hp.as_i64().unwrap() as i32
        );
        let idle = host.actor_idle();
        for (j, slot) in [source, target].into_iter().enumerate() {
            let expected = &pc[j];
            let number = |i: usize| expected[i].as_i64().unwrap() as i32;
            let flag = |i: usize| expected[i].as_bool().unwrap();
            let actor = b.actor(slot).context("missing combatant")?;
            let meter = b.timeline().meter(slot).context("missing meter")?;
            let entity = host.arena.actor(slot).context("missing entity")?;
            let controller = RoleController::get_role_controller(entity.clone())
                .context("missing controller")?;
            let name = controller.inner::<RoleController>().active_animation_name();
            check!("hp", (slot, actor.vitals.current.hp), (slot, number(0)));
            check!("enabled", (slot, actor.vitals.enabled), (slot, flag(1)));
            check!(
                "feedback",
                (slot, b.feedback.model_enabled(slot)),
                (slot, flag(2))
            );
            check!("visible", (slot, entity.visible()), (slot, flag(3)));
            check!("idle", (slot, idle[slot]), (slot, number(4) == 0));
            check!(
                "clip",
                (slot, name.as_str()),
                (slot, expected[5].as_str().unwrap())
            );
            check!(
                "tick",
                (slot, host.actor_clock.ticks(slot)),
                (slot, (number(6) % number(7)) as u32)
            );
            check!(
                "meter",
                (slot, meter.ready, meter.action),
                (slot, number(8), number(9))
            );
            let pos = entity.transform().borrow().position();
            let wanted = at(&expected[10]);
            if distance(pos, wanted) > 0.002 {
                differences
                    .entry("motion")
                    .or_insert_with(|| format!("F{n} slot {slot} PC {wanted:?} Rust {pos:?}"));
            }
        }
    }
    if packets != changes {
        differences.insert("changes", format!("PC {changes:?} Rust {packets:?}"));
    }
    if let Some(note) = host.commands.battle().compare_enemy_units(&row["final"]) {
        differences.insert("final units", note);
    }
    Ok(differences)
}

fn compare_weapons(file: &str, count: usize, frames: usize, packets: usize) {
    let path = PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap()).join(file);
    let rows: Vec<Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(rows.len(), count);
    let assets = assets();
    let mut failures = BTreeMap::new();
    let mut bad = 0;
    let mut total_frames = 0usize;
    let mut total_packets = 0usize;
    let mut examples = std::collections::BTreeSet::new();
    // A focused check can replay just the two sides of a dispatch
    // boundary without loading the models for all other orders.
    let selected = std::env::var("PAL3_ENEMY_WEAPON_CASES").ok().map(|list| {
        list.split(',')
            .map(|s| {
                let n = s.trim().parse::<usize>().expect("Invalid weapon case");
                assert!(n < count);
                n
            })
            .collect::<std::collections::BTreeSet<_>>()
    });
    let mut replayed = 0;
    for (index, row) in rows.into_iter().enumerate() {
        if selected
            .as_ref()
            .is_some_and(|cases| !cases.contains(&index))
        {
            continue;
        }
        replayed += 1;
        total_frames += row["frames"].as_array().unwrap().len();
        if let Some(hits) = row["hits"].as_array() {
            for hit in hits {
                total_packets += hit[1].as_u64().unwrap() as usize;
            }
        } else {
            total_packets += row["packets"].as_array().unwrap().len();
        }
        let diff = if row["defense"].is_string() || row["duel"] == true {
            opposed_orders(&assets, &row)
        } else {
            weapon_order(&assets, &row)
        }
        .unwrap_or_else(|e| BTreeMap::from([("error", format!("{e:#}"))]));
        bad += usize::from(!diff.is_empty());
        for (kind, note) in diff {
            let n = failures.entry(kind).or_insert(0usize);
            if examples.insert((
                kind,
                row["source"].as_u64(),
                row["subtype"].as_u64(),
                row["role"].as_u64(),
            )) {
                let detail = if row["duel"] == true {
                    format!(
                        "delay={} reverse={} hp={}",
                        row["delay"], row["reverse"], row["hp"]
                    )
                } else if row["defense"].is_string() {
                    format!("{} seed={} hp={}", row["defense"], row["seed"], row["hp"])
                } else {
                    row["variation"].to_string()
                };
                eprintln!(
                    "{}Hz x{} {}/{} {detail} {kind} {note}",
                    row["hz"], row["scale"], row["role"], row["weapon"]
                );
            }
            *n += 1;
        }
    }
    if let Some(cases) = selected {
        assert_eq!(replayed, cases.len());
    } else {
        assert_eq!((total_frames, total_packets), (frames, packets));
    }
    eprintln!(
        "{file} {replayed} orders {total_frames} frames {total_packets} packets, {bad} rows differed"
    );
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from tools/pal3_enemy_melee.py"]
fn native_enemy_weapon_live() {
    compare_weapons("weapon_live.json", 268, 25049, 412);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from tools/pal3_enemy_melee.py"]
fn native_enemy_weapon_jumps() {
    compare_weapons("weapon_jumps.json", 135, 3524, 94);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from tools/pal3_enemy_melee.py"]
fn native_enemy_interrupted_returns() {
    compare_weapons("return_live.json", 75, 3075, 115);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from tools/pal3_enemy_reflect.py"]
fn native_enemy_reflected_melees() {
    compare_weapons("reflect_live.json", 78, 9906, 142);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from tools/pal3_enemy_duels.py"]
fn native_enemy_simultaneous_melees() {
    compare_weapons("duel_live.json", 80, 3221, 195);
}
