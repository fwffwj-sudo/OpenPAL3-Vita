//! A terminal snapshot freezes the wallet and character fields. Group and
//! actor callbacks can still mutate the same inventory after this snapshot.

use super::super::{
    CombatRng,
    battle::{AttackOutcome, AttackReport, BattleState, PhysicalActor},
    casting_presentation::CastingStep,
    commands::CastingReport,
    loot::{StackLoss, TheftReport},
    magic::SpellReport,
    melee_presentation::MeleeStep,
    presentation_host::PresentationHostStep,
    timeline::Opening,
};
use super::{
    BattleOutcome, BattleSettlement, DeathCredit, InventoryState, PersistentState, Resources,
    SettlementFailure, StatsData, tests::load_settlement_data,
};
use crate::openpal3::states::stats::Attributes;
use serde::Deserialize;

fn append_loss(step: &mut PresentationHostStep, source: usize, loss: StackLoss) {
    let mut melee = MeleeStep::default();
    melee.hits.push(AttackReport {
        target: 0,
        outcome: AttackOutcome::Hit,
        critical: false,
        evaded: false,
        reflected: false,
        recipient: Some(0),
        hp_delta: 0,
        hp_change: 0,
        qi_change: 0,
        mp_change: 0,
        charge_interrupted: false,
        theft: None,
        stack_loss: Some(loss),
    });
    step.melees.push((source, melee));
}

fn append_cast(
    step: &mut PresentationHostStep,
    role: usize,
    id: u32,
    consumed: Option<u32>,
    stolen: Option<TheftReport>,
) {
    step.casts.push((
        role,
        CastingStep {
            spell_id: id,
            callback: Some(CastingReport {
                presentation: Default::default(),
                effect: Some(SpellReport {
                    consumed_item: consumed,
                    stolen_item: stolen.and_then(|report| report.item),
                    theft: stolen,
                    ..Default::default()
                }),
            }),
            ..Default::default()
        },
    ));
}

fn bag(inventory: &InventoryState) -> Vec<(u32, i32)> {
    inventory.stacks().iter().map(|s| (s.id, s.count)).collect()
}

#[test]
fn live_and_staged_bags_follow_cast_group_order_then_verify_the_914_index() {
    let mut world = PersistentState::new("OpenPAL3".into());
    let before = world.battle_fields();
    let mut initial = before.clone();
    initial.inventory.add_stack(6113, 1);
    initial.inventory.add_stack(6202, 2);
    world
        .commit_battle_fields(&before, initial.clone())
        .unwrap();
    // A lower task-group hole belongs to Zixuan. The final 6113 is
    // removed before Jingtian gets a new one. It must go at the end.
    let mut step = PresentationHostStep::default();
    append_cast(&mut step, 3, 4401, Some(6113), None);
    append_cast(
        &mut step,
        0,
        4101,
        None,
        Some(TheftReport {
            presented: true,
            money: 0,
            item: Some((6113, 1)),
        }),
    );
    append_loss(
        &mut step,
        9,
        StackLoss {
            index: 0,
            id: 6202,
            count: 2,
        },
    );
    let staged = step.inventory_after(&initial.inventory).unwrap().unwrap();
    assert_eq!(bag(&staged), [(6113, 1)]);
    step.casts.reverse();
    assert_eq!(
        step.publish_live_inventory(&mut world),
        Err(SettlementFailure::StaleWorld)
    );
    assert_eq!(world.battle_fields(), initial);
    step.casts.reverse();
    step.publish_live_inventory(&mut world).unwrap();
    assert_eq!(world.inventory(), &staged);
}

#[test]
fn late_inventory_orders_dispatch_party_then_enemy_and_rejects_partial_steps() {
    let mut world = PersistentState::new("OpenPAL3".into());
    let before = world.battle_fields();
    let mut after = before.clone();
    for (id, count) in [(6101, 1), (6113, 1), (6119, 1), (6202, 98)] {
        after.inventory.add_stack(id, count)
    }
    after.money = 500;
    let mut plan = BattleSettlement {
        before: before.clone(),
        after,
        formation: [None; 5],
        report: super::SettlementReport {
            pending_experience: [0; 5],
            applied_experience: [0; 5],
            levels: [1; 5],
            money_gained: 0,
            items: vec![],
            handbook_roles: vec![],
            learned_spells: vec![],
            gains: vec![],
            result_cards: [None; 5],
        },
    };
    let mut step = PresentationHostStep::default();
    step.spent_items.extend([6101, 6119]);
    append_loss(
        &mut step,
        10,
        StackLoss {
            index: 1,
            id: 6202,
            count: 98,
        },
    );
    append_cast(&mut step, 3, 4401, Some(6113), None);
    append_cast(
        &mut step,
        0,
        4101,
        None,
        Some(TheftReport {
            presented: true,
            money: 53,
            item: Some((6202, 5)),
        }),
    );
    let unmodified = plan.after.clone();
    assert_eq!(
        plan.apply_late_inventory(&step),
        Err(SettlementFailure::StaleWorld)
    );
    assert_eq!(plan.after, unmodified);
    step.melees[0].1.hits[0].stack_loss.as_mut().unwrap().count = 99;
    plan.apply_late_inventory(&step).unwrap();
    assert_eq!(plan.before, before);
    assert_eq!(world.battle_fields(), before);
    assert_eq!(plan.after.money, 500);
    assert_eq!(bag(&plan.after.inventory), [(6119, 1)]);
    assert_eq!(plan.after.inventory.pearl_uses.remaining(6119), Some(2));
    plan.commit(&mut world).unwrap();
    assert_eq!(world.money(), 500);
    assert_eq!(bag(world.inventory()), [(6119, 1)]);
}

#[derive(Deserialize)]
struct Trace {
    cases: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    player: usize,
    action: u32,
    onset: i32,
    edge: usize,
    work: Option<usize>,
    frames: Vec<Frame>,
}
#[derive(Deserialize)]
struct Frame {
    index: usize,
    before: Snapshot,
    awarded: Snapshot,
    after: Snapshot,
    calls: Vec<Call>,
}
#[derive(Deserialize)]
struct Snapshot {
    phase: i32,
    actor9: Option<(i32, u8, u32, u32, u32)>,
    hp10: i32,
    enabled10: bool,
    role10: u32,
    drop10: u32,
    source10: u32,
    time10: u32,
    money: i32,
    battle_money: i32,
    exp: i32,
    level: i32,
    bag: Vec<(u32, i32)>,
    saved: [i32; 3],
    battle: [i32; 3],
}
#[derive(Deserialize)]
struct Call {
    at: String,
    actor9: Option<(i32, u8)>,
    packet: Option<[i32; 4]>,
    caller: Option<String>,
    seed: Option<u32>,
    item: Option<u32>,
    count: Option<i32>,
    prior: Option<Vec<(u32, i32)>>,
}

fn res([hp, qi, mp]: [i32; 3]) -> Resources {
    Resources { hp, qi, mp }
}

impl Snapshot {
    fn prepare(&self, player: usize, data: &StatsData) -> (PersistentState, BattleState) {
        let mut value = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
        value["money"] = self.money.into();
        value["party"]["members"][0] = false.into();
        value["party"]["members"][player] = true.into();
        let stats = &mut value["stats"]["characters"][player];
        stats["level"] = self.level.into();
        stats["experience"] = self.exp.into();
        stats["current"] = serde_json::to_value(res(self.saved)).unwrap();
        let mut world: PersistentState = serde_json::from_value(value).unwrap();
        let old = world.battle_fields();
        let mut staged = old.clone();
        for &(id, count) in &self.bag {
            staged.inventory.add_stack(id, count)
        }
        world.commit_battle_fields(&old, staged).unwrap();
        let mut actors = std::array::from_fn(|_| None);
        actors[player] = Some(PhysicalActor::new(
            self.level,
            Attributes {
                hp: 10000,
                qi: 100,
                mp: 500,
                ..Default::default()
            },
            res(self.battle),
        ));
        for (slot, role, hp, enabled, drop, source, time) in [
            (8, 7370, 0, false, 0, u32::MAX, 0),
            (
                10,
                self.role10,
                self.hp10,
                self.enabled10,
                self.drop10,
                self.source10,
                self.time10,
            ),
        ]
        .into_iter()
        .chain(self.actor9.map(|(hp, enabled, drop, source, time)| {
            (9, 7394, hp, enabled != 0, drop, source, time)
        })) {
            let mut enemy = PhysicalActor::new(
                data.combat_role(role).unwrap().level,
                Attributes {
                    hp: hp.max(1),
                    ..Default::default()
                },
                res([hp, 0, 0]),
            );
            enemy.role_id = Some(role);
            enemy.vitals.enabled = enabled;
            enemy.extra_drop = drop;
            if slot != 8 && !enabled {
                enemy.death_credit = Some(DeathCredit {
                    source: source as i32,
                    time: f32::from_bits(time),
                });
            }
            actors[slot] = Some(enemy);
        }
        (
            world,
            BattleState::new(actors, Opening::PartyReady, 1, self.battle_money),
        )
    }

    fn compare(&self, plan: &BattleSettlement, player: usize, id: &str) {
        assert_eq!(plan.after.money, self.money, "{id}");
        assert_eq!(bag(&plan.after.inventory), self.bag, "{id}");
        let stats = plan.after.stats.character(player as i32).unwrap();
        assert_eq!(
            (stats.level(), stats.experience()),
            (self.level, self.exp),
            "{id}"
        );
        assert_eq!(stats.current(), res(self.saved), "{id}");
    }
}
#[test]
#[ignore = "requires original assets and PAL3_SETTLEMENT_LATE"]
fn late_packets_see_awards_and_only_mutate_the_world_inventory() {
    let path = std::env::var("PAL3_SETTLEMENT_LATE").unwrap();
    let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(trace.cases.len(), 163);
    assert_eq!(
        trace
            .cases
            .iter()
            .map(|case| case.frames.len())
            .sum::<usize>(),
        2472
    );
    assert_eq!(replay(&trace), (147, 24, 6, 2));
}

#[test]
#[ignore = "requires original assets and PAL3_SETTLEMENT_RACE"]
fn cast_callbacks_change_the_bag_before_same_frame_physical_markers() {
    let path = std::env::var("PAL3_SETTLEMENT_RACE").unwrap();
    let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(trace.cases.len(), 108);
    assert_eq!(
        trace
            .cases
            .iter()
            .map(|case| case.frames.len())
            .sum::<usize>(),
        1692
    );
    let (mut simultaneous, mut lethal) = (0, 0);
    for case in &trace.cases {
        if case.work != Some(case.edge) || case.onset < case.edge as i32 {
            continue;
        }
        let frame = &case.frames[case.edge];
        let packets: Vec<_> = frame
            .calls
            .iter()
            .filter_map(|call| Some((call.packet?, call.actor9?)))
            .collect();
        let target = if case.action == 4405 { -1 } else { 10 };
        let player = case.player as i32;
        let hp9 = if case.action == 4405 { 0 } else { 540 };
        assert_eq!(
            packets,
            [
                ([0x104, case.action as i32, player, target], (540, 1)),
                ([0x103, 0, 9, player], (hp9, 1)),
            ]
        );
        simultaneous += 1;
        if hp9 == 0 {
            let next = &case.frames[case.edge + 1].before;
            let (hp, enabled, _, source, _) = next.actor9.unwrap();
            assert_eq!((hp, enabled, source), (0, 0, 3));
            lethal += 1;
        }
    }
    assert_eq!((simultaneous, lethal), (24, 4));
    assert_eq!(replay(&trace), (108, 29, 24, 12));
}

fn replay(trace: &Trace) -> (usize, usize, usize, usize) {
    let data = load_settlement_data();
    let (mut selected, mut losses, mut steals, mut uses) = (0, 0, 0, 0);
    for (index, case) in trace.cases.iter().enumerate() {
        let Some(first) = case
            .frames
            .iter()
            .position(|frame| frame.before.phase == 2 && frame.awarded.phase == 5)
        else {
            continue;
        };
        selected += 1;
        let snapshot = &case.frames[first].before;
        let (mut state, mut battle) = snapshot.prepare(case.player, &data);
        let unchanged = state.battle_fields();
        let mut plan =
            BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true)
                .unwrap();
        plan.install_staged_inventory(&mut battle, &data);
        for frame in &case.frames[first..] {
            let id = format!(
                "case {index} action {} terminal {} frame {}",
                case.action, case.onset, frame.index
            );
            frame.awarded.compare(&plan, case.player, &id);
            let mut step = PresentationHostStep::default();
            let mut theft = None;
            let mut ingredient = None;
            let mut roll = None;
            // Throw costs from 0x515198 precede 0x4f7910 on the selection frame.
            // The snapshots already include these. Only replay subsequent callbacks.
            let boundary = frame
                .calls
                .iter()
                .position(|call| call.at == "0x4fca80")
                .unwrap();
            for call in &frame.calls[boundary + 1..] {
                match (call.at.as_str(), call.caller.as_deref()) {
                    ("0x4f2232", _) => {
                        let mirror: Vec<_> = battle
                            .item_bag
                            .menu_entries()
                            .map(|(id, count, _)| (id, count))
                            .collect();
                        assert_eq!(call.prior.as_ref().unwrap(), &mirror, "{id}");
                        let mut rng = CombatRng::new(call.seed.unwrap());
                        roll = battle.item_bag.take(&mut rng);
                        assert_eq!(rng.draws(), 1);
                    }
                    ("0x40cf60", Some("0x4f2281")) => {
                        let loss = roll.take().unwrap();
                        assert_eq!(
                            (loss.id, loss.count),
                            (call.item.unwrap(), call.count.unwrap()),
                            "{id}"
                        );
                        append_loss(&mut step, if case.work.is_some() { 9 } else { 10 }, loss);
                        losses += 1;
                    }
                    ("0x4f17c0", _) => {
                        theft = Some(TheftReport {
                            presented: true,
                            money: frame.after.battle_money - frame.awarded.battle_money,
                            item: None,
                        });
                        steals += 1;
                    }
                    ("0x40ccf0", Some("0x4f19fd")) => {
                        let (item, count) = (call.item.unwrap(), call.count.unwrap());
                        theft.as_mut().unwrap().item = Some((item, count));
                        battle.item_bag.receive(item, count, &data);
                    }
                    ("0x40cf60", Some("0x4f2af5")) => {
                        ingredient = call.item;
                        assert!(battle.item_bag.consume_ingredient(ingredient.unwrap()));
                        uses += 1;
                    }
                    ("0x40ccf0" | "0x40cf60", _) => panic!("unrecognized late grant {id}"),
                    _ => {}
                }
            }
            assert!(roll.is_none(), "{id}");
            if ingredient.is_some() || theft.is_some() {
                append_cast(&mut step, case.player, case.action, ingredient, theft);
            }
            plan.apply_late_inventory(&step).unwrap();
            frame.after.compare(&plan, case.player, &id);
            assert_eq!(plan.before, unchanged, "{id}");
            assert_eq!(state.battle_fields(), unchanged, "{id}");
        }
        let finalized = plan.after.clone();
        let report = plan.commit(&mut state).unwrap();
        assert_eq!(state.battle_fields(), finalized);
        assert_eq!(report.items, [(6202, 3)]);
    }
    (selected, losses, steals, uses)
}
