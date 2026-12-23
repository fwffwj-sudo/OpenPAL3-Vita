//! Replay the two native growth tables and the award / write-back boundary.
//! The PC probe starts at 0x4fa930 with the exact award from one 7302.

use super::super::{
    battle::{BattleState, PhysicalActor},
    timeline::Opening,
};
use super::{
    BattleSettlement, Gain, PersistentState, Resources, SettlementPath, tests::load_settlement_data,
};
use crate::openpal3::states::stats::Attributes;
use serde::Deserialize;

#[derive(Deserialize)]
struct Trace {
    coordinates: Vec<[i32; 2]>,
    growth: [Vec<[i32; 5]>; 5],
    progression: Vec<Sample>,
    groups: Vec<Group>,
}

#[derive(Deserialize)]
struct Input {
    role: usize,
    level: i32,
    exp: i32,
    pending: i32,
    gear: [i32; 5],
    bonus: [i32; 5],
    base: [i32; 5],
    stats: [i32; 5],
    current: [i32; 3],
    enabled: bool,
    removed: bool,
}

#[derive(Deserialize)]
struct Snapshot {
    level: i32,
    exp: i32,
    pending: i32,
    current: [i32; 3],
    stats: [i32; 5],
    base: [i32; 5],
    world_level: i32,
    world_exp: i32,
    world_current: [i32; 3],
    world_atk_def: [i32; 2],
}

#[derive(Deserialize)]
struct Sample {
    before: Input,
    stage: Snapshot,
    after: Snapshot,
}

fn load_trace() -> Trace {
    let path = std::env::var("PAL3_SETTLEMENT_PROGRESSION").expect("PAL3_SETTLEMENT_PROGRESSION");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn attributes([hp, qi, mp, attack, defense]: [i32; 5]) -> Attributes {
    Attributes {
        hp,
        qi,
        mp,
        attack,
        defense,
        ..Default::default()
    }
}

fn resources([hp, qi, mp]: [i32; 3]) -> Resources {
    Resources { hp, qi, mp }
}

#[test]
#[ignore = "requires original assets and PAL3_SETTLEMENT_PROGRESSION"]
fn award_growth_and_resource_copyback_match_pc() {
    let trace = load_trace();
    let data = load_settlement_data();
    assert_eq!(trace.coordinates.len(), 300);
    assert_eq!(trace.progression.len(), 1525);
    assert!(trace.growth.iter().all(|levels| levels.len() == 100));
    for [exp, level] in trace.coordinates {
        assert_eq!(data.level_for_experience(exp), level, "exp={exp}");
    }
    let template = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
    let enemy = data.combat_role(7302).unwrap();
    for (index, sample) in trace.progression.iter().enumerate() {
        let Input {
            role,
            level,
            exp,
            enabled,
            removed,
            ..
        } = sample.before;
        let input = &sample.before;
        let before = trace.growth[role][level as usize - 1];
        let mut value = template.clone();
        value["party"]["members"][0] = false.into();
        value["party"]["members"][role] = true.into();
        let stats = &mut value["stats"]["characters"][role];
        stats["level"] = level.into();
        stats["experience"] = exp.into();
        stats["base"] = serde_json::to_value(attributes(input.base)).unwrap();
        stats["current"] = serde_json::to_value(resources(input.current)).unwrap();
        let mut state: PersistentState = serde_json::from_value(value).unwrap();
        let mut actors = std::array::from_fn(|_| None);
        let mut actor =
            PhysicalActor::new(level, attributes(input.stats), resources(input.current));
        actor.vitals.enabled = enabled;
        actor.vitals.removed = removed;
        actors[role] = Some(actor);
        let mut defeated =
            PhysicalActor::new(enemy.level, attributes([1, 0, 0, 0, 0]), resources([0; 3]));
        defeated.role_id = Some(7302);
        defeated.vitals.enabled = false;
        actors[5] = Some(defeated);
        let battle = BattleState::new(actors, Opening::PartyReady, 1, 500);
        let plan =
            BattleSettlement::prepare_for(&battle, &state, &data, SettlementPath::Victory, true)
                .unwrap();
        let report = plan.commit(&mut state).unwrap();
        let actual = state.stats().character(role as i32).unwrap();
        let stage = &sample.stage;
        let out = &sample.after;
        let card = report.result_cards[role].as_ref().unwrap();
        let id = format!("case {index}: role={role}, level={level}, exp={exp}");
        assert_eq!(report.pending_experience[role], input.pending, "{id}");
        assert_eq!(
            report.applied_experience[role],
            stage.exp.wrapping_sub(exp),
            "{id}"
        );
        assert_eq!(report.levels[role], stage.level, "{id}");
        assert_eq!(card.level, stage.level, "{id}");
        assert_eq!(card.earned_experience, stage.pending, "{id}");
        assert_eq!(card.current, resources(stage.current), "{id}");
        assert_eq!(
            card.maximum,
            resources(stage.stats[..3].try_into().unwrap()),
            "{id}"
        );
        let gained: Vec<_> = report
            .gains
            .iter()
            .filter_map(|gain| match *gain {
                Gain::Level { role, level } => Some((role, level)),
                _ => None,
            })
            .collect();
        assert_eq!(
            gained,
            (stage.level > level)
                .then_some((role as i32, stage.level))
                .into_iter()
                .collect::<Vec<_>>(),
            "{id}"
        );
        assert_eq!((stage.world_level, stage.world_exp), (level, exp), "{id}");
        assert_eq!(stage.world_current, input.current, "{id}");
        assert_eq!(stage.world_atk_def, input.base[3..], "{id}");
        assert_eq!(
            (actual.level(), actual.experience()),
            (out.world_level, out.world_exp),
            "{id}"
        );
        assert_eq!(actual.current(), resources(out.world_current), "{id}");
        assert_eq!(actual.base(), attributes(out.base), "{id}");
        assert_eq!(
            [actual.base().attack, actual.base().defense],
            out.world_atk_def,
            "{id}"
        );
        for i in 0..5 {
            assert_eq!(input.base[i], before[i] + input.bonus[i], "{id}");
            assert_eq!(
                out.base[i],
                trace.growth[role][stage.level as usize - 1][i] + input.bonus[i],
                "{id}"
            );
            assert_eq!(stage.base[i], out.base[i], "{id}");
            assert_eq!(stage.stats[i], stage.base[i] + input.gear[i], "{id}");
        }
    }
}

#[derive(Deserialize)]
struct Group {
    roles: [u32; 6],
    phase: u8,
    full: bool,
    party: Vec<i32>,
    center: bool,
    seed: u32,
    bursts: Vec<Burst>,
    enemies: [Enemy; 6],
    bag: Vec<(u32, i32)>,
    grants: Vec<(u32, i32)>,
    known: Vec<u32>,
    players: Vec<[i32; 9]>,
    money: i32,
}

#[derive(Deserialize)]
struct Burst {
    normalized: bool,
    source: usize,
    spell: u32,
    time: u32,
    targets: Vec<usize>,
    enemies: [Enemy; 6],
    draws: u32,
    end: u32,
}

#[derive(Deserialize)]
struct Enemy {
    id: u32,
    hp: i32,
    enabled: bool,
    source: i32,
    time: u32,
    drop: u32,
}

fn check_enemies(id: &str, battle: &BattleState, expected: &[Enemy; 6]) {
    for (index, out) in expected.iter().enumerate() {
        let slot = index + 5;
        let actor = battle.actor(slot).unwrap();
        assert_eq!(actor.role_id, Some(out.id), "{id} slot {slot}");
        assert_eq!(actor.vitals.current.hp, out.hp, "{id} slot {slot}");
        assert_eq!(actor.vitals.enabled, out.enabled, "{id} slot {slot}");
        assert_eq!(actor.extra_drop, out.drop, "{id} slot {slot}");
        if out.hp <= 0 {
            let death = actor.death_credit.unwrap();
            assert_eq!(
                (death.source, death.time.to_bits()),
                (out.source, out.time),
                "{id} slot {slot}"
            );
        }
    }
}

#[test]
#[ignore = "requires original assets and PAL3_SETTLEMENT_PROGRESSION"]
fn area_packet_credits_rng_drops_and_rewards_match_pc() {
    use super::super::{battle::AttackPattern, loot::CorpseDrop, magic::SpellTargets};
    let samples = load_trace().groups;
    assert_eq!(samples.len(), 77);
    let data = load_settlement_data();
    for (index, case) in samples.iter().enumerate() {
        let mut actors = std::array::from_fn(|_| None);
        let mut slots = [None; 11];
        let mut value = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
        for (role, &hp) in case.party.iter().enumerate() {
            value["party"]["members"][role] = true.into();
            value["favor"][role] = 5.into();
            let stats = &mut value["stats"]["characters"][role];
            stats["level"] = 1.into();
            stats["experience"] = 0.into();
            stats["current"] = serde_json::to_value(resources([88, 18, 26])).unwrap();
            let mut actor =
                PhysicalActor::new(1, attributes([120, 25, 40, 50, 20]), resources([hp, 4, 5]));
            actor.vitals.enabled = hp > 0;
            slots[role] = Some(if case.center && role + 1 == case.party.len() {
                6
            } else {
                role as u8 + 1
            });
            actors[role] = Some(actor);
        }
        for (i, &role) in case.roles.iter().enumerate() {
            let row = data.combat_role(role).unwrap();
            let mut actor =
                PhysicalActor::new(row.level, attributes([1, 0, 0, 0, 0]), resources([1, 0, 0]));
            actor.role_id = Some(role);
            actor.corpse_drop = CorpseDrop {
                item: row.corpse_item,
                spell: row.corpse_spell,
                chance: row.corpse_chance,
            };
            actors[i + 5] = Some(actor);
        }
        let mut state: PersistentState = serde_json::from_value(value).unwrap();
        let mut battle = BattleState::new(actors, Opening::PartyReady, case.seed, 500);
        battle.set_formation(slots, [AttackPattern::Single; 11]);
        let id = format!(
            "group {index}: spell {}, phase {}, full {}, center {}",
            case.bursts[0].spell, case.phase, case.full, case.center
        );
        for burst in &case.bursts {
            if burst.normalized {
                battle.normalize_resources();
            }
            assert!(
                battle
                    .timeline_mut()
                    .advance_to(f32::from_bits(burst.time), [true; 11])
            );
            let mask = std::array::from_fn(|slot| burst.targets.contains(&slot));
            let packet = battle
                .resolve_party_spell_packet(
                    burst.source,
                    data.magic(burst.spell).unwrap(),
                    SpellTargets::Group(mask),
                    [true; 11],
                    false,
                )
                .unwrap();
            assert_eq!(
                packet
                    .targets
                    .iter()
                    .map(|row| row.target)
                    .collect::<Vec<_>>(),
                burst.targets,
                "{id}"
            );
            assert_eq!(
                (battle.rng().draws(), battle.rng().state()),
                (burst.draws, burst.end),
                "{id}"
            );
            check_enemies(&id, &battle, &burst.enemies);
        }
        battle.normalize_resources();
        check_enemies(&id, &battle, &case.enemies);
        let path = if case.phase == 2 {
            SettlementPath::Victory
        } else {
            SettlementPath::Escape
        };
        let report = BattleSettlement::prepare_for(&battle, &state, &data, path, !case.full)
            .unwrap()
            .commit(&mut state)
            .unwrap();
        assert_eq!(state.money(), case.money, "{id}");
        assert_eq!(report.items, case.grants, "{id}");
        assert_eq!(report.handbook_roles, case.known, "{id}");
        let stacks: Vec<_> = state
            .inventory()
            .stacks()
            .iter()
            .map(|stack| (stack.id, stack.count))
            .collect();
        assert_eq!(stacks, case.bag, "{id}");
        assert_eq!(case.players.len(), case.party.len(), "{id}");
        let favor = state.battle_fields().favor;
        for (role, expected) in case.players.iter().enumerate() {
            let stats = state.stats().character(role as i32).unwrap();
            let Resources { hp, qi, mp } = stats.current();
            let actual = [
                report.pending_experience[role],
                stats.experience(),
                stats.level(),
                hp,
                qi,
                mp,
                favor[role],
            ];
            assert_eq!(actual, expected[..7], "{id} role {role}");
        }
    }
}

#[derive(Deserialize)]
struct TransferTrace {
    cases: Vec<Transfer>,
}
#[derive(Deserialize)]
struct Transfer {
    party: Vec<Option<i32>>,
    player: Vec<Option<[i32; 3]>>,
    removed: Vec<usize>,
    source: i32,
    roles: [u32; 6],
    outcome: String,
    initial: Vec<(u32, i32)>,
    other: usize,
    seed: u32,
    retire: bool,
    transactions: Vec<Transaction>,
    active: usize,
    enemies: [(i32, bool, u32); 6],
    created: Vec<(u8, i32)>,
    notices: Vec<(usize, u8)>,
    tracked: i32,
    result: [i32; 3],
    bag: Vec<(u32, i32)>,
    known: Vec<u32>,
    grants: Vec<(u32, i32)>,
    after: Vec<[i32; 7]>,
    money: i32,
}

#[derive(Deserialize)]
struct Transaction {
    slot: usize,
    pool: (i32, u32, i32),
    left: (i32, u32, i32),
    presented: bool,
    wallet: i32,
    saved: i32,
    bag: Vec<(u32, i32)>,
    draws: u32,
    end: u32,
    groups: usize,
}

fn bag_rows(state: &PersistentState) -> Vec<(u32, i32)> {
    state
        .inventory()
        .stacks()
        .iter()
        .map(|stack| (stack.id, stack.count))
        .collect()
}

fn credit_stack(state: &mut PersistentState, id: u32, count: i32) {
    let before = state.battle_fields();
    let mut after = before.clone();
    after.inventory.add_stack(id, count);
    state.commit_battle_fields(&before, after).unwrap();
}

impl Transfer {
    fn reconstruct(
        &self,
        id: &str,
        data: &super::StatsData,
        labels: &super::super::ending_rewards::RewardLabels,
    ) -> (PersistentState, BattleState) {
        use super::super::{
            CombatRng, battle::AttackPattern, ending_rewards::TheftNotices, loot::StealPool,
        };
        let mut actors = std::array::from_fn(|_| None);
        let mut value = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
        value["money"] = 660.into();
        let mut slots = [None; 11];
        for (role, player) in self.player.iter().enumerate() {
            value["party"]["members"][role] = player.is_some().into();
            let Some(current) = player else { continue };
            value["favor"][role] = 5.into();
            let stats = &mut value["stats"]["characters"][role];
            stats["level"] = 1.into();
            stats["experience"] = 0.into();
            stats["current"] = serde_json::to_value(resources([88, 18, 26])).unwrap();
            let mut actor =
                PhysicalActor::new(1, attributes([120, 25, 40, 50, 20]), resources(*current));
            actor.vitals.enabled = current[0] > 0;
            actor.vitals.removed = self.removed.contains(&role);
            actors[role] = Some(actor);
            slots[role] = Some([3, 5, 1, 2, 4][role]);
        }
        let mut state: PersistentState = serde_json::from_value(value).unwrap();
        for &(item, count) in &self.initial {
            credit_stack(&mut state, item, count)
        }
        let mut pools = [StealPool::default(); 6];
        for (i, &role) in self.roles.iter().enumerate() {
            let row = data.combat_role(role).unwrap();
            let (hp, enabled, extra) = self.enemies[i];
            let mut actor = PhysicalActor::new(
                row.level,
                attributes([hp.max(1), 0, 0, 0, 0]),
                resources([hp, 0, 0]),
            );
            actor.role_id = Some(role);
            actor.vitals.enabled = enabled;
            actor.death_credit = (!enabled).then_some(super::DeathCredit {
                source: self.source,
                time: 2.,
            });
            actor.extra_drop = extra;
            actors[i + 5] = Some(actor);
            pools[i] = StealPool {
                money: i32::from(row.stealable_money),
                item_id: row.stealable_item,
                item_count: i32::from(row.stealable_item_count),
            };
        }
        let mut wallet = 500;
        let mut notices = TheftNotices::default();
        let mut rng = CombatRng::new(self.seed);
        for tx in &self.transactions {
            let pool = &mut pools[tx.slot - 5];
            assert_eq!((pool.money, pool.item_id, pool.item_count), tx.pool, "{id}");
            let grant = pool.take(&mut rng, || notices.has_capacity(self.other));
            assert_eq!((pool.money, pool.item_id, pool.item_count), tx.left, "{id}");
            assert_eq!((rng.draws(), rng.state()), (tx.draws, tx.end), "{id}");
            wallet += grant.money;
            if let Some((item, count)) = grant.item {
                credit_stack(&mut state, item, count)
            }
            assert_eq!(
                notices.publish(grant, labels, data, 0.).unwrap(),
                tx.presented,
                "{id}"
            );
            assert_eq!(notices.active_count() + self.other, tx.groups, "{id}");
            assert_eq!((wallet, state.money()), (tx.wallet, tx.saved), "{id}");
            assert_eq!(bag_rows(&state), tx.bag, "{id}");
        }
        if self.retire {
            notices = TheftNotices::default()
        }
        assert_eq!(self.active, notices.active_count() + self.other, "{id}");
        let cancel = self.party[0].is_some() && matches!(self.outcome.as_str(), "win" | "timeout");
        assert_eq!(
            self.notices,
            vec![(0, u8::from(cancel)); notices.active_count()],
            "{id}"
        );
        let mut battle = BattleState::new(actors, Opening::PartyReady, self.seed, wallet);
        battle.set_formation(slots, [AttackPattern::Single; 11]);
        (state, battle)
    }
    fn check_selection(&self, id: &str, battle: &BattleState) -> (SettlementPath, bool) {
        use super::super::{
            ending_group::GROUP_CAPACITY,
            lifecycle::{BattleSettings, BattleTerminal, TerminalPhase, TerminalSignals},
        };
        if self.outcome == "escape" {
            let available = self.active < GROUP_CAPACITY;
            assert_eq!(
                self.created,
                if available { vec![(23, -1)] } else { vec![] },
                "{id}"
            );
            assert_eq!(self.tracked, 0, "{id}");
            assert_eq!(self.result, [5, 2, 2], "{id}");
            return (SettlementPath::Escape, available);
        }
        let mut terminal = BattleTerminal::new(BattleSettings {
            max_rounds: 5,
            ..Default::default()
        });
        let mut signals = TerminalSignals {
            rounds: if self.outcome == "timeout" { 5 } else { 0 },
            blocking_hit_group: false,
            victory_group_active: false,
            active_presentations: self.active as i32,
        };
        let phase = terminal.select(battle, signals).unwrap();
        assert_eq!(phase as i32, self.result[0], "{id}");
        let (path, available) = if phase == TerminalPhase::Victory {
            let members = BattleSettlement::victory_group_members(battle);
            let mut expected = vec![];
            for kind in [22, 24] {
                for (role, &present) in members.iter().enumerate() {
                    if present {
                        expected.push((kind, role as i32));
                    }
                }
            }
            expected.push((23, -1));
            expected.truncate(GROUP_CAPACITY - self.active);
            assert_eq!(self.created, expected, "{id}");
            let available = BattleSettlement::victory_reward_available(battle, self.active);
            assert_eq!(available, self.tracked > 0, "{id}");
            signals.victory_group_active = available;
            (SettlementPath::Victory, available)
        } else {
            assert_eq!(
                self.created,
                if self.active < GROUP_CAPACITY {
                    vec![(25, -1)]
                } else {
                    vec![]
                },
                "{id}"
            );
            (SettlementPath::Defeat, false)
        };
        signals.active_presentations += self.created.len() as i32;
        terminal.finish(signals);
        assert_eq!(
            terminal.outcome().map_or(0, |v| v as i32),
            self.result[1],
            "{id}"
        );
        signals.victory_group_active = false;
        signals.active_presentations -= self
            .created
            .iter()
            .filter(|&&(kind, _)| matches!(kind, 23 | 25))
            .count() as i32;
        terminal.finish(signals);
        assert_eq!(
            terminal.outcome().map_or(0, |v| v as i32),
            self.result[2],
            "{id}"
        );
        assert!(terminal.finish(signals).is_none());
        (path, available)
    }
}

#[test]
#[ignore = "requires original assets and PAL3_SETTLEMENT_TRANSFER"]
fn prior_steals_group_pressure_and_terminal_writeback_match_pc() {
    use super::super::ending_rewards::RewardLabels;
    use common::store_ext::StoreExt2;
    let data = load_settlement_data();
    let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let labels = RewardLabels::parse(
        &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/lang.txt")
            .unwrap(),
    )
    .unwrap();
    let path = std::env::var("PAL3_SETTLEMENT_TRANSFER").unwrap();
    let trace: TransferTrace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(trace.cases.len(), 75);
    assert_eq!(
        trace
            .cases
            .iter()
            .map(|sample| sample.transactions.len())
            .sum::<usize>(),
        510
    );
    for (index, sample) in trace.cases.iter().enumerate() {
        let id = format!(
            "transfer {index} {} occupied {}",
            sample.outcome, sample.active
        );
        let (mut state, battle) = sample.reconstruct(&id, &data, &labels);
        let (path, available) = sample.check_selection(&id, &battle);
        let prepare =
            || BattleSettlement::prepare_for(&battle, &state, &data, path, available).unwrap();
        let (plan, duplicate) = (prepare(), prepare());
        let report = plan.commit(&mut state).unwrap();
        assert_eq!(state.money(), sample.money, "{id}");
        assert_eq!(report.items, sample.grants, "{id}");
        assert_eq!(report.handbook_roles, sample.known, "{id}");
        assert_eq!(bag_rows(&state), sample.bag, "{id}");
        let after = state.battle_fields();
        let mut expected = sample.after.iter();
        for role in state.party().members() {
            let stats = state.stats().character(role).unwrap();
            let Resources { hp, qi, mp } = stats.current();
            let actual = [
                report.pending_experience[role as usize],
                stats.experience(),
                stats.level(),
                hp,
                qi,
                mp,
                after.favor[role as usize],
            ];
            assert_eq!(actual, *expected.next().unwrap(), "{id} role {role}");
        }
        assert!(expected.next().is_none());
        // A second prepared copy cannot duplicate anything already written.
        if duplicate.before != after {
            assert_eq!(
                duplicate.commit(&mut state),
                Err(super::SettlementFailure::StaleWorld),
                "{id}"
            );
        } else {
            duplicate.commit(&mut state).unwrap();
        }
        assert_eq!(state.battle_fields(), after, "{id}");
    }
}
