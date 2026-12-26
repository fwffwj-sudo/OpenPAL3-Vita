//! Authored party commands driven by the actual CPU model and group clocks.
//! PC injection stops at the selected order. No pose, marker or hit is supplied.
use super::*;
use crate::openpal3::{
    combat::{
        battle::technique_tests::arm_sword, cast_effects::CastEffects, magic::SpellTargets,
        setup::BattleSetup,
    },
    states::magic::SpellProgress,
};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};

const ROSTER: [usize; 7] = [0, 1, 2, 3, 4, 5, 10];
const PARTY: [u32; 5] = [101, 104, 106, 107, 102];

type Pose = (String, u32, u32, usize);
type Metrics = [i64; 7];
type Frame = (
    i32,
    i32,
    String,
    u32,
    u32,
    usize,
    Metrics,
    u32,
    u32,
    [f32; 3],
    u32,
    [i32; 7],
    [Pose; 6],
);
type Placement = (usize, u8, u8, f32, f32, f32);

#[derive(Deserialize)]
struct Action {
    id: u32,
    source: usize,
    weapons: [u32; 5],
    action: u32,
    rank: u8,
    seed: u32,
    slots: [Placement; 7],
    targets: Vec<usize>,
    initial: Metrics,
    before: Value,
    #[serde(default)]
    live_effects: bool,
    #[serde(default)]
    admitted: Vec<(usize, i32)>,
    frames: Vec<Frame>,
    samples: Vec<(usize, [i32; 4], Value)>,
    staging: Vec<(usize, [(u8, f32, f32, f32); 7])>,
    #[serde(rename = "final")]
    after: Value,
}

#[derive(Deserialize)]
struct Oracle {
    hz: u32,
    scale: u32,
    dt: f32,
    rows: Vec<Action>,
}

fn compare_units(b: &BattleState, expected: &Value) -> Option<String> {
    let mut units = expected.clone();
    // The shared enemy oracle encodes a player's role by slot alone.
    for (slot, role) in PARTY.into_iter().enumerate() {
        assert_eq!(units[slot]["role"], role);
        units[slot]["role"] = Value::from(0);
    }
    b.compare_enemy_units(&units)
}

fn metrics(b: &BattleState, row: &Action) -> Metrics {
    let caster = b.actor(row.source).unwrap();
    let v = caster.vitals.current;
    let gu = b
        .item_bag
        .menu_entries()
        .find(|r| r.0 == 6113)
        .map_or(0, |r| r.1);
    let uses = b
        .party_magic()
        .and_then(|known| known.progress(row.source as i32, row.action))
        .map_or(0, |known| known.uses);
    let charge = caster
        .magic_sword_charge
        .map_or(0, |sword| sword.charge.to_bits());
    [
        v.hp.into(),
        v.qi.into(),
        v.mp.into(),
        b.money().into(),
        charge.into(),
        gu.into(),
        uses.into(),
    ]
}

fn setup(
    assets: &Rc<AssetManager>,
    row: &Action,
    scale: f32,
) -> Result<Box<BattlePresentationHost>> {
    let data = assets.stats_data();
    let mut formation = [None; ACTOR_SLOTS];
    for &(slot, index, ..) in &row.slots {
        formation[slot] = Some(index);
    }
    let mut host = party_host(assets, formation, |actors| {
        for slot in 0..5 {
            let mut member = PhysicalActor::new(
                20,
                Attributes {
                    hp: 10000,
                    qi: 100,
                    mp: 1000,
                    attack: 80,
                    defense: 30,
                    speed: 8,
                    luck: 1,
                    ..Default::default()
                },
                Resources {
                    hp: 3000,
                    qi: 100,
                    mp: 500,
                },
            );
            // 0x4ed8c0 and 0x4edd60 run before the combined action is
            // selected. The manual stats are the final values, but the
            // physical contribution still uses all three weapon fields.
            let weapon = data.item(row.weapons[slot]).unwrap();
            assert_eq!(weapon.subtype, row.slots[slot].2);
            member.weapon_subtype = weapon.subtype;
            member.reduced_pattern = slot == 0 || matches!(weapon.subtype, 0 | 1 | 3 | 4 | 7);
            member.hit_divisor = weapon.hit_divisor.max(1);
            member.element_table = weapon.elements.map(|flag| u32::from(flag) << 16);
            actors[slot] = Some(member);
        }
        for (slot, role) in [(5, 706), (10, 7301)] {
            actors[slot] = Some(BattleSetup::build_enemy(&data, role).unwrap().0);
        }
    });
    let roster = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
    let mut b = BattleState::new(roster, Opening::PartyReady, row.seed, 5000);
    for slot in [5, 10] {
        let enemy = b.actor_mut_for_test(slot);
        enemy.vitals.maximum.hp = 10000;
        enemy.vitals.current.hp = 10000;
    }
    b.set_formation(formation, [AttackPattern::Single; ACTOR_SLOTS]);
    b.set_arena_element(0);
    b.item_bag.receive(6113, 3, &data);
    b.combinations = data.combined_actions().to_vec();
    let source = row.source;
    let combined = (501..=510).contains(&row.id);
    let sword = (2201..=2224).contains(&row.id);
    if combined {
        // 0x4f3e20 for the prerequisites can queue groups 10 and 22
        // before the 0x10e order. This also changes the next vacant slot.
        b.feedback
            .begin(0., std::array::from_fn(|i| formation[i].is_some()));
        let rule = data
            .combined_actions()
            .iter()
            .find(|r| r.id == row.id)
            .unwrap();
        assert_eq!(rule.action, row.action);
        for i in 1..4 {
            let Some(slot) = PARTY.iter().position(|&id| id == rule.roles[i]) else {
                continue;
            };
            let status = match rule.conditions[i] {
                -1 => continue,
                26 => 1,
                value => (value + 1) as usize,
            };
            assert!(b.apply_party_condition(slot, status, true));
            if status == 24 {
                b.actor_mut_for_test(slot).vitals.current.hp = 100;
            } else if status == 25 {
                b.actor_mut_for_test(slot).vitals.enabled = false;
            }
        }
        assert!(b.party_combined_trigger(source, row.action, rule));
    } else if sword {
        arm_sword(&mut b, row.id);
    }
    let mut known: [BTreeMap<u32, SpellProgress>; 5] = Default::default();
    if row.action != 0 {
        known[source].insert(
            row.action,
            SpellProgress {
                level: row.rank - 1,
                uses: 0,
            },
        );
    }
    b.set_party_magic(serde_json::from_value(
        serde_json::json!({ "learned": known }),
    )?);
    b.seed_decision_for_test(row.seed);
    if let Some(problem) = compare_units(&b, &row.before) {
        bail!("initial actors {problem}");
    }
    if metrics(&b, row) != row.initial {
        bail!(
            "initial metrics {:?} vs {:?}",
            metrics(&b, row),
            row.initial
        );
    }

    let starts = ArenaConfig::load(assets)?.rest_positions(&formation)?;
    b.timeline_mut().enable_patch_precision();
    for &(slot, _, _, x, y, z) in &row.slots {
        b.timeline_mut().set_progress(
            slot,
            if slot == source { READY_THRESHOLD } else { 0 },
            0,
            false,
        );
        b.timeline_mut().hold_actor(slot, slot != source);
        let point = starts[slot].unwrap();
        let expected = [x, y, z];
        assert_eq!([-point.x, point.y, -point.z], expected, "slot {slot}");
        host.actor_clock.reset(slot);
        host.arena.rest_positions[slot] = Some(point);
        host.arena
            .actor(slot)
            .unwrap()
            .transform()
            .borrow_mut()
            .set_position(&point);
    }
    host.commands = BattleCommands::new(b);
    host.commands.set_running(true);
    host.set_max_rounds(99);
    host.time = 0.;
    host.elapsed = 0.;
    host.cast_effects = CastEffects::new(0.);
    host.cast_effects.set_world_scale_for_test(scale);
    // The baseline PC run has no live graphics handles. Keep 4101's labels.
    if (combined || sword || matches!(row.id, 4106 | 4205 | 4304 | 4504 | 4505))
        && !row.live_effects
    {
        host.trial_assets = None;
    }
    if sword {
        host.queue_sword_command(source)
            .map_err(|err| anyhow::anyhow!("Sword {err:?}"))?;
    } else if row.action == 0 {
        host.queue_attack(source, 10)?;
    } else {
        let spell = data.magic(row.action).context("Missing learned action")?;
        let targets = match spell.target_mode {
            1 | 3 => SpellTargets::Single(row.targets[0]),
            2 | 4 => SpellTargets::Group(std::array::from_fn(|i| row.targets.contains(&i))),
            _ => unreachable!(),
        };
        host.queued[source] = Some(
            host.commands
                .queue_party_spell(source, spell, row.rank, targets)
                .map_err(|err| anyhow::anyhow!("Cannot queue {} {err:?}", row.action))?,
        );
    }
    Ok(host)
}

fn replay(
    assets: &Rc<AssetManager>,
    row: &Action,
    dt: f64,
    scale: f32,
) -> Result<BTreeMap<&'static str, String>> {
    let mut host = setup(assets, row, scale)?;
    // The duration probe substitutes 4ca400 for 4c0c10. The separate
    // Action runs below keep the real callback active.
    host.cast_effects.timing_only_actions = row.live_effects;
    let source = row.source;
    let mut faults = BTreeMap::new();
    let mut callbacks = Vec::new();
    let mut admitted = Vec::new();
    let mut staging = row.staging.iter().peekable();
    let mut positions = None;
    for (index, frame) in row.frames.iter().enumerate() {
        let n = index + 1;
        let step = host.advance(dt).with_context(|| format!("F{n}"))?;
        if let Some(reason) = host.blocked() {
            bail!("F{n} blocked {reason}");
        }
        for (slot, cast) in &step.casts {
            admitted.extend(cast.visuals.iter().map(|v| (n, v.effect_id)));
            if cast.callback.as_ref().is_some_and(|cb| cb.effect.is_some()) {
                callbacks.push((n, *slot, cast.spell_id));
            }
        }
        host.update_models_precise(dt);
        let b = host.commands.battle();
        let meter = b.timeline().meter(source).unwrap();
        let idle = host.actor_idle();
        let ordered = host.queued[source].is_some() || host.casts[source].is_some();
        macro_rules! check {
            ($kind:expr, $actual:expr, $expected:expr) => {{
                let (actual, expected) = ($actual, $expected);
                if actual != expected {
                    faults
                        .entry($kind)
                        .or_insert_with(|| format!("F{n} PC {expected:?}, Rust {actual:?}"));
                }
            }};
        }
        check!("meter", (meter.ready, meter.action), (frame.0, frame.1));
        check!("values", metrics(b, row), frame.6);
        check!(
            "rng",
            (b.rng().draws(), b.rng().state()),
            (frame.7, frame.8)
        );
        check!("scale", host.cast_effects.scale().to_bits(), frame.10);
        check!("order", ordered, n < row.frames.len());
        let hp = ROSTER.map(|slot| b.actor(slot).unwrap().vitals.current.hp);
        check!("hp", hp, frame.11);
        if staging.peek().is_some_and(|p| p.0 == n) {
            positions = Some(&staging.next().unwrap().1);
        }
        let mut others = frame.12.iter();
        for (i, slot) in ROSTER.into_iter().enumerate() {
            let entity = host.arena.actor(slot).context("No model")?;
            let controller =
                RoleController::get_role_controller(entity.clone()).context("No role")?;
            let current = controller.inner::<RoleController>().active_animation_name();
            let (clip, tick, length, pending) = if slot == source {
                (&frame.2, frame.3, frame.4, frame.5)
            } else {
                let (name, key, len, tasks) = others.next().unwrap();
                (name, *key, *len, *tasks)
            };
            // The manager-only graph replaces 0x4c0c10 with a duration
            // gate. Its party poses and paths are not model observations.
            // pc_party_action_501 covers the real Action callback separately.
            if row.live_effects && (501..=510).contains(&row.id) && slot < 5 {
                continue;
            }
            check!(
                if slot == source {
                    "source pose"
                } else {
                    "other pose"
                },
                (slot, current.as_str()),
                (slot, clip.as_str())
            );
            check!(
                if slot == source {
                    "source tick"
                } else {
                    "other tick"
                },
                (slot, host.actor_clock.ticks(slot)),
                (slot, tick % length)
            );
            check!(
                if slot == source {
                    "source idle"
                } else {
                    "other idle"
                },
                (slot, idle[slot]),
                (slot, pending == 0)
            );
            let target = if let Some(all) = positions {
                let (visible, x, y, z) = all[i];
                check!("visibility", (slot, entity.visible()), (slot, visible != 0));
                [x, y, z]
            } else if slot == source {
                frame.9
            } else {
                continue;
            };
            let p = entity.transform().borrow().position();
            let pos = [-p.x, p.y, -p.z];
            if pos.iter().zip(target).any(|(x, y)| (x - y).abs() > 0.0006) {
                faults
                    .entry("motion")
                    .or_insert_with(|| format!("F{n} slot {slot} PC {target:?}, Rust {pos:?}"));
            }
        }
        for (due, _, units) in &row.samples {
            if n == *due
                && let Some(problem) = compare_units(b, units)
            {
                faults.insert("effect", format!("F{n} {problem}"));
            }
        }
    }
    assert!(staging.next().is_none());
    let hits: Vec<_> = row
        .samples
        .iter()
        .map(|(n, packet, _)| (*n, packet[2] as usize, packet[1] as u32))
        .collect();
    if hits != callbacks {
        faults.insert("callback", format!("PC {hits:?}, Rust {callbacks:?}"));
    }
    if row.live_effects && admitted != row.admitted {
        faults.insert(
            "effects",
            format!("PC {:?}, Rust {admitted:?}", row.admitted),
        );
    }
    if let Some(problem) = compare_units(host.commands.battle(), &row.after) {
        faults.insert("final", problem);
    }
    host.arena.scene.unload();
    Ok(faults)
}

fn compare(hz: u32, scale: u32, expected: usize) {
    compare_live("party_live", hz, scale, expected);
}

fn compare_live(prefix: &str, hz: u32, scale: u32, expected: usize) {
    let path = PathBuf::from(std::env::var("PAL3_PARTY_LIVE_ORACLE").unwrap())
        .join(format!("{prefix}_{hz}_{scale}.json"));
    let oracle: Oracle = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        (oracle.hz, oracle.scale, oracle.dt),
        (hz, scale, 1.0 / hz as f32)
    );
    assert_eq!(oracle.rows.len(), 93);
    let assets = assets();
    let mut total = 0;
    let mut failed = BTreeMap::new();
    let mut bad = 0;
    for row in &oracle.rows {
        assert_eq!(row.live_effects, prefix == "party_live_fx");
        let diff = replay(&assets, row, oracle.dt.into(), scale as f32)
            .unwrap_or_else(|err| BTreeMap::from([("error", format!("{err:#}"))]));
        total += row.frames.len();
        bad += usize::from(!diff.is_empty());
        for (kind, note) in diff {
            let n = failed.entry(kind).or_insert(0usize);
            if *n < 3 || !matches!(kind, "effect" | "final") {
                eprintln!("{hz}Hz x{scale} {} {kind} {note}", row.id);
            }
            *n += 1;
        }
    }
    eprintln!(
        "{hz}Hz x{scale} {} party actions {total} frames, {bad} rows differed",
        oracle.rows.len()
    );
    assert_eq!(total, expected);
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_live.py"]
fn pc_party_live_30_3() {
    compare(30, 3, 5320);
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_live.py"]
fn pc_party_live_30_1() {
    compare(30, 1, 11948);
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_live.py"]
fn pc_party_live_60_3() {
    compare(60, 3, 10076);
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_live.py"]
fn pc_party_live_60_1() {
    compare(60, 1, 23334);
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_live_fx.py"]
fn pc_party_live_fx_30_3() {
    compare_live("party_live_fx", 30, 3, 11782);
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_action.py"]
fn pc_party_action_501() -> Result<()> {
    combined_action(&assets(), 501)
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_action.py"]
fn pc_combined_action_handoffs() -> Result<()> {
    let assets = assets();
    for id in 502..=510 {
        combined_action(&assets, id).with_context(|| format!("combined {id}"))?;
    }
    Ok(())
}

fn combined_action(assets: &Rc<AssetManager>, id: u32) -> Result<()> {
    use crate::openpal3::combat::effect_world::ActorTrack;
    #[derive(Deserialize)]
    struct ActionCase {
        #[serde(flatten)]
        order: Action,
        actions: Vec<(usize, usize, u32)>,
        ownership: Vec<(usize, Vec<usize>)>,
    }
    let path = PathBuf::from(std::env::var("PAL3_PARTY_LIVE_ORACLE")?)
        .join(format!("party_action_{id}.json"));
    let pc: ActionCase = serde_json::from_slice(&std::fs::read(path)?)?;
    let row = &pc.order;
    assert_eq!((row.id, row.live_effects), (id, true));
    let mut host = setup(assets, row, 3.)?;
    let dt = f64::from(1.0f32 / 30.);
    let mut ownership = Vec::new();
    let mut hits = Vec::new();
    let mut plays = Vec::new();
    let mut previous = [0; 5];
    let mut released = None;
    let mut requests = Vec::new();
    for n in 1..=row.frames.len() {
        let step = host.advance(dt)?;
        if let Some(message) = host.blocked() {
            bail!("F{n} blocked {message}");
        }
        for event in host.cast_effects.actor_tracks() {
            if let ActorTrack::Step {
                slot,
                clip: Some(clip),
                ..
            } = event
            {
                requests.push((n, *slot, *clip));
            }
        }
        for (_, cast) in step.casts {
            if cast.finished {
                released = Some(n);
            }
            if cast.callback.as_ref().is_some_and(|cb| cb.effect.is_some()) {
                hits.push(n);
            }
        }
        host.update_models_precise(dt);
        let active: Vec<_> = (0..5).filter(|&i| host.actor_clock.has_action(i)).collect();
        if ownership.last().is_none_or(|(_, slots)| slots != &active) {
            ownership.push((n, active));
        }
        for (slot, last) in previous.iter_mut().enumerate() {
            let entity = host.arena.actor(slot).unwrap();
            let controller = RoleController::get_role_controller(entity.clone()).unwrap();
            let role = controller.inner::<RoleController>();
            if host.actor_clock.has_action(slot) && role.playback_id() != *last {
                let name = role.active_animation_name();
                plays.push((n, slot, name.strip_prefix('z').unwrap().parse::<u32>()?));
            }
            *last = role.playback_id();
            // Both a velocity track and a positional return are authored.
            if id == 501 && ((n == 76 && slot == 0) || (n == 86 && slot == 1)) {
                let (_, x, y, z) = row
                    .staging
                    .iter()
                    .rev()
                    .find(|entry| entry.0 <= n)
                    .unwrap()
                    .1[slot];
                let point = entity.transform().borrow().position();
                assert!(
                    (point.x + x).abs() < 0.1
                        && (point.y - y).abs() < 0.1
                        && (point.z + z).abs() < 0.1,
                    "F{n} actor {slot}"
                );
            }
        }
    }
    eprintln!(
        "{id} requests {} {ownership:?} hits {hits:?} done {released:?}",
        requests.len()
    );
    assert_eq!(requests, pc.actions, "{id} requests");
    // The model scan sees the final request for each (frame,slot).
    // Keep both calls in the separate, ordered comparison above.
    let last_plays: BTreeMap<_, _> = requests
        .into_iter()
        .map(|(n, slot, id)| ((n, slot), id))
        .collect();
    assert_eq!(
        plays,
        last_plays
            .into_iter()
            .map(|((n, slot), id)| (n, slot, id))
            .collect::<Vec<_>>(),
        "{id} plays"
    );
    assert_eq!(ownership, pc.ownership, "{id} owners");
    assert_eq!(hits, [row.samples[0].0], "{id} callback");
    assert_eq!(released, Some(row.frames.len()), "{id} retirement");
    assert!(host.queued[row.source].is_none() && host.casts[row.source].is_none());
    assert!(compare_units(host.commands.battle(), &row.after).is_none());
    for slot in 0..5 {
        assert!(
            host.arena.actor_at_rest(slot)?,
            "combined {id} actor {slot} did not return"
        );
    }
    host.arena.scene.unload();
    Ok(())
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_action.py"]
fn pc_skill_action_handoffs() -> Result<()> {
    #[derive(Deserialize)]
    struct Trace {
        #[serde(flatten)]
        order: Action,
        actions: Vec<(usize, usize, u32)>,
        ownership: Vec<(usize, Vec<usize>)>,
    }
    let root = PathBuf::from(std::env::var("PAL3_PARTY_LIVE_ORACLE")?);
    let assets = assets();
    let dt = f64::from(1.0f32 / 30.);
    for id in [4106, 4205, 4304, 4504, 4505] {
        let trace: Trace = serde_json::from_slice(&std::fs::read(
            root.join(format!("party_action_{id}.json")),
        )?)?;
        let row = &trace.order;
        assert_eq!((row.id, row.live_effects), (id, true));
        let mut host = setup(&assets, row, 3.)?;
        let slot = row.source;
        let mut last = 0;
        let mut requests = Vec::new();
        let mut hits = Vec::new();
        let mut ownership = Vec::new();
        let mut released = None;
        for n in 1..=row.frames.len() + 8 {
            let step = host
                .advance(dt)
                .with_context(|| format!("{id} frame {n}"))?;
            if let Some(message) = host.blocked() {
                bail!("{id} F{n} {message}");
            }
            for (_, cast) in step.casts {
                if cast.callback.is_some_and(|c| c.effect.is_some()) {
                    hits.push(n);
                }
                if cast.finished {
                    released = Some(n);
                }
            }
            host.update_models_precise(dt);
            let active = host.actor_clock.has_action(slot);
            let owned = if active { vec![slot] } else { vec![] };
            if ownership
                .last()
                .is_none_or(|(_, previous)| previous != &owned)
            {
                ownership.push((n, owned));
            }
            let ctl = RoleController::get_role_controller(host.arena.actor(slot).unwrap()).unwrap();
            let role = ctl.inner::<RoleController>();
            if active && last != role.playback_id() {
                let name = role.active_animation_name();
                requests.push((
                    n,
                    slot,
                    name.strip_prefix('z')
                        .context("action clip")?
                        .parse::<u32>()?,
                ));
            }
            last = role.playback_id();
            if released.is_some() {
                break;
            }
        }
        eprintln!(
            "{id} hits {hits:?} takeover {ownership:?} done {released:?}, PC {}",
            row.frames.len()
        );
        assert_eq!(requests, trace.actions, "skill {id}");
        assert_eq!(ownership, trace.ownership, "skill {id}");
        assert_eq!(hits, [row.samples[0].0], "skill {id}");
        assert_eq!(released, Some(row.frames.len()), "skill {id}");
        assert!(compare_units(host.commands.battle(), &row.after).is_none());
        assert!(host.arena.actor_at_rest(slot)?);
        host.arena.scene.unload();
    }
    Ok(())
}
