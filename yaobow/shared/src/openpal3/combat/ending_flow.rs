//! End-to-end comparison with the original 0x513060 update loop.
//! The PC host exercises the real group callbacks. This test replays the
//! preceding scan's signals, then commits the report through the story bridge.

use super::super::{
    battle::{AttackPattern, BattleState, PhysicalActor},
    ending_gains::GainLabels,
    ending_group::{DefeatPresentation, EndingEvent, VictoryEvent, VictoryPresentation},
    ending_music::EndingMusicState,
    ending_rewards::RewardLabels,
    ending_ui::{EndingUiInput, EndingUiStep},
    lifecycle::{
        BattleOutcome, BattleSettings, BattleTerminal, StoryBattleLifecycle, TerminalPhase,
        TerminalSignals,
    },
    timeline::{ACTOR_SLOTS, Opening},
};
use super::{
    BattleSettlement, DeathCredit, Gain, PersistentState, Resources, SettlementReport, StatsData,
    tests::load_settlement_data,
};
use crate::openpal3::states::stats::Attributes;
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
struct Trace {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Actor {
    role: usize,
    current: [i32; 3],
    pending: i32,
    saved: [i32; 4],
    level: i32,
    affection: i32,
    favor: i32,
    poisons: [u8; 5],
    field_poison: [u8; 5],
    formation: [u8; 7],
    slot: u8,
    spells: Vec<(u32, u8, u8)>,
    skills: Vec<u32>,
}

#[derive(Deserialize)]
struct Card {
    role: usize,
    current: [f32; 3],
    maximum: [f32; 3],
    uses: [String; 6],
}

#[derive(Deserialize)]
struct Frame {
    now: f32,
    pressed: bool,
    cancel: bool,
    banner: bool,
    fade: [u8; 4],
    notice: Option<usize>,
    #[serde(default)]
    display: Vec<(usize, [i32; 2], Option<i32>)>,
    phase: i32,
    count: i32,
    active: bool,
    published: i32,
}

type Task = (String, f32, i32, i32, i32);

#[derive(Deserialize)]
struct Case {
    variant: String,
    enabled: bool,
    phase: i32,
    block: bool,
    limit: bool,
    bonus: bool,
    skill: bool,
    enemies: Vec<u32>,
    dead: Vec<usize>,
    actors: Vec<Actor>,
    settled: Vec<Actor>,
    money: i32,
    items: Vec<(u32, i32)>,
    known: Vec<u32>,
    groups: Vec<(i32, usize, Vec<Task>)>,
    #[serde(default)]
    cards: Vec<Card>,
    frames: Vec<Frame>,
}

impl Case {
    fn prepare(&self, data: &StatsData) -> (PersistentState, BattleState) {
        let mut world = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
        world["money"] = 660.into();
        world["party"]["members"] = serde_json::to_value([false; 5]).unwrap();
        // These traces start with explicit spell books, including empty ones.
        // New-game spells and cast counts must not leak into the replay.
        world["magic"]["learned"] = serde_json::json!([{}, {}, {}, {}, {}]);
        let mut actors = std::array::from_fn(|_| None);
        let mut slots = [None; ACTOR_SLOTS];
        let mut favor = [0; 5];
        for player in &self.actors {
            let j = player.role;
            let [hp, qi, mp, exp] = player.saved;
            world["party"]["members"][j] = true.into();
            world["party"]["formation_slots"][j] = player.formation[6].into();
            world["favor"][j] = player.affection.into();
            let stats = &mut world["stats"]["characters"][j];
            stats["level"] = player.level.into();
            stats["experience"] = exp.into();
            stats["poisons"] = serde_json::to_value(player.field_poison).unwrap();
            stats["current"] = serde_json::to_value(Resources { hp, qi, mp }).unwrap();

            let [hp, qi, mp] = player.current;
            let mut actor = PhysicalActor::new(
                player.level,
                Attributes {
                    hp: 120,
                    qi: 25,
                    mp: 40,
                    ..Default::default()
                },
                Resources { hp, qi, mp },
            );
            // PC 0x4f7880 normalizes the lethal poison frame before 0x4f7910.
            actor.vitals.enabled = hp > 0;
            actor.poison.active = player.poisons.map(|n| n != 0);
            slots[j] = Some(player.slot);
            favor[j] = player.favor - player.affection;
            actors[j] = Some(actor);
        }
        for (i, &id) in self.enemies.iter().enumerate() {
            let dead = self.dead.contains(&i);
            let mut actor = PhysicalActor::new(
                data.combat_role(id).unwrap().level,
                Attributes {
                    hp: 10,
                    ..Default::default()
                },
                Resources {
                    hp: if dead { 0 } else { 10 },
                    qi: 0,
                    mp: 0,
                },
            );
            actor.role_id = Some(id);
            actor.vitals.enabled = !dead;
            if dead {
                actor.death_credit = Some(DeathCredit {
                    source: 0,
                    time: 1.0,
                });
                if self.bonus {
                    actor.extra_drop = 6512;
                }
            }
            actors[5 + i] = Some(actor);
        }
        let mut state: PersistentState = serde_json::from_value(world).unwrap();
        for player in &self.actors {
            for &id in &player.skills {
                assert!(state.magic_mut().learn(player.role as i32, id, data));
            }
            for &(id, uses, rank) in &player.spells {
                assert_eq!(rank, 0);
                assert!(state.magic_mut().learn(player.role as i32, id, data));
                for _ in 0..uses {
                    state.magic_mut().record_cast(player.role, id);
                }
            }
        }
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 500);
        battle.set_formation(slots, [AttackPattern::Single; ACTOR_SLOTS]);
        battle.protection_favor = favor;
        battle.set_party_magic(state.magic().clone());
        if self.skill {
            battle.record_party_cast(0, 301);
        }
        (state, battle)
    }

    fn publish(
        &self,
        battle: &BattleState,
        state: &PersistentState,
        data: &StatsData,
        gains: &GainLabels,
        rewards: &RewardLabels,
    ) -> (BattleOutcome, BattleSettlement) {
        if self.phase == 4 {
            // The reward group is still live when ordinary escape publishes.
            let last = self.frames.last().unwrap();
            assert!(last.active);
            assert_eq!(last.published, 2);
            return (
                BattleOutcome::Victory,
                BattleSettlement::prepare_escape(battle, state, data, true).unwrap(),
            );
        }
        if self.phase == 6 {
            // A forced result 4 has no identified natural admission path.
            assert_eq!(self.frames.last().unwrap().published, 4);
            return (
                BattleOutcome::Other,
                BattleSettlement::prepare(battle, state, data, BattleOutcome::Other, true).unwrap(),
            );
        }
        let mut terminal = BattleTerminal::new(BattleSettings {
            max_rounds: 5,
            ..Default::default()
        });
        let mut count = i32::from(self.block);
        let mut active = false;
        let mut plan = None;
        let mut victory = None;
        let mut defeat = None;
        let mut music = EndingMusicState::default();
        let mut banner = false;
        let mut fade = [0; 4];
        for (i, frame) in self.frames.iter().enumerate() {
            // 0x4f7910 runs before this frame's 0x4fca80. A fresh terminal
            // group is immediately counted even before the first scan.
            let mut signals = TerminalSignals {
                rounds: if self.limit { 5 } else { 0 },
                blocking_hit_group: self.block && count > 0,
                victory_group_active: active,
                active_presentations: count,
            };
            if let Some(phase) = terminal.select(battle, signals) {
                assert!(plan.is_none());
                let outcome = match phase {
                    TerminalPhase::Victory => BattleOutcome::Victory,
                    TerminalPhase::Defeat => BattleOutcome::Defeat,
                    _ => unreachable!(),
                };
                let prepared =
                    BattleSettlement::prepare(battle, state, data, outcome, true).unwrap();
                if outcome == BattleOutcome::Victory {
                    victory = Some(
                        VictoryPresentation::new(
                            frame.now,
                            prepared.report(),
                            gains,
                            rewards,
                            data,
                        )
                        .unwrap(),
                    );
                    signals.victory_group_active = true;
                } else {
                    defeat = Some(DefeatPresentation::new(frame.now).unwrap());
                }
                plan = Some(prepared);
                signals.active_presentations += 1;
            }
            assert_eq!(terminal.phase() as i32, frame.phase, "{} {i}", self.variant);
            let result = terminal.finish(signals);
            assert_eq!(
                result.map_or(0, |n| n as i32),
                frame.published,
                "{} {i}",
                self.variant
            );
            assert!(terminal.finish(signals).is_none());
            if result.is_some() {
                // No extra confirmation or wait for the independent counter
                // animations after native publication.
                assert_eq!(i + 1, self.frames.len());
                break;
            }
            let input = EndingUiInput {
                pressed: frame.pressed,
                cancelled: frame.cancel,
                ..Default::default()
            };
            let mut notice = None;
            let mut update = |step: &EndingUiStep| {
                if let Some((_, show)) = step.banner {
                    banner = show;
                }
                if let Some(color) = step.fade {
                    fade = color;
                }
            };
            if let Some(host) = &mut victory {
                let step = host
                    .advance_to(frame.now, input, self.enabled, true, &mut music)
                    .unwrap();
                for event in step.events {
                    match event {
                        VictoryEvent::Ui(step) => update(&step),
                        VictoryEvent::Gain { index, step } if !step.finished => {
                            notice = Some(index)
                        }
                        VictoryEvent::Reward { index, step } if !step.finished => {
                            notice = Some(index)
                        }
                        _ => (),
                    }
                }
                active = step.active;
                host.advance_rows_to(frame.now, true).unwrap();
                assert_eq!(
                    host.panel().visible(),
                    !frame.display.is_empty(),
                    "{} {i}",
                    self.variant
                );
                if host.panel().visible() {
                    let display = host
                        .panel()
                        .rows()
                        .iter()
                        .map(|r| (r.role, r.position, r.experience))
                        .collect::<Vec<_>>();
                    assert_eq!(display, frame.display, "{} {i}", self.variant);
                }
            } else if let Some(host) = &mut defeat {
                let step = host
                    .advance_to(frame.now, input, self.enabled, true, &mut music)
                    .unwrap();
                for event in step.events {
                    if let EndingEvent::Ui(step) = event {
                        update(&step);
                    }
                }
                active = step.active;
            }
            assert_eq!(
                (banner, fade, notice),
                (frame.banner, frame.fade, frame.notice),
                "{} {i}",
                self.variant
            );
            assert_eq!(active, frame.active, "{} {i}", self.variant);
            // The concurrent camera/actor groups are supplied by the PC
            // trace. The ending group's state was calculated independently.
            count = frame.count;
        }
        (terminal.outcome().unwrap(), plan.unwrap())
    }

    fn check(&self, state: &PersistentState, data: &StatsData, report: &SettlementReport) {
        let name = &self.variant;
        let mut gains = Vec::new();
        let mut items = Vec::new();
        let mut money = 0;
        for (_, _, tasks) in self.groups.iter().filter(|(kind, _, _)| *kind == 23) {
            for (address, _, role, arg, extra) in tasks {
                let (role, arg, extra) = (*role, *arg, *extra);
                match address.as_str() {
                    "0x5025c0" => gains.push(Gain::Level { role, level: arg }),
                    "0x502950" => gains.push(Gain::LearnedSpell {
                        role,
                        spell: arg as u32,
                    }),
                    "0x502cc0" => gains.push(Gain::SpellLevel {
                        role,
                        spell: arg as u32,
                        level: extra as u8,
                    }),
                    "0x5027e0" if role != 0 => money += extra,
                    "0x5027e0" => items.push((arg as u32, extra)),
                    _ => (),
                }
            }
        }
        assert_eq!(report.gains, gains, "{name}");
        assert_eq!(report.items, items, "{name}");
        assert_eq!(report.money_gained, money, "{name}");
        let bag: Vec<_> = state
            .inventory()
            .stacks()
            .iter()
            .map(|s| (s.id, s.count))
            .collect();
        assert_eq!(bag, self.items, "{name}");
        assert_eq!(state.money(), self.money, "{name}");
        assert_eq!(report.handbook_roles, self.known, "{name}");
        assert_eq!(
            state.encountered_enemies().collect::<BTreeSet<_>>(),
            self.known.iter().copied().collect(),
            "{name}"
        );
        let fields = state.battle_fields();
        for expected in &self.settled {
            let j = expected.role;
            let role = j as i32;
            let stats = state.stats().character(role).unwrap();
            let Resources { hp, qi, mp } = stats.current();
            assert_eq!(
                [hp, qi, mp, stats.experience()],
                expected.saved,
                "{name} {role}"
            );
            assert_eq!(stats.level(), expected.level, "{name} {role}");
            assert_eq!(stats.poisons(), &expected.field_poison, "{name} {role}");
            assert_eq!(
                report.pending_experience[j], expected.pending,
                "{name} {role}"
            );
            assert_eq!(fields.favor[j], expected.affection, "{name} {role}");
            assert_eq!(
                state.party().formation_slot(role),
                Some(expected.formation[6]),
                "{name} {role}"
            );
            for spell in data.magics().filter(|s| s.usable_by[j] && s.kind <= 3) {
                let progress = state.magic().progress(role, spell.id);
                if spell.kind == 0 {
                    assert_eq!(
                        progress.is_some(),
                        expected.skills.contains(&spell.id),
                        "{name} {role} {}",
                        spell.id
                    );
                } else {
                    let observed = expected.spells.iter().find(|row| row.0 == spell.id);
                    assert_eq!(
                        progress.map(|s| (s.uses, s.level)),
                        observed.map(|s| (s.1, s.2)),
                        "{name} {role} {}",
                        spell.id
                    );
                }
            }
        }
        assert_eq!(
            report.result_cards.iter().flatten().count(),
            self.cards.len(),
            "{name}"
        );
        for card in &self.cards {
            let row = report.result_cards[card.role].unwrap();
            let values = |r: Resources| [r.hp as f32, r.qi as f32, r.mp as f32];
            assert_eq!(values(row.current), card.current, "{name}");
            assert_eq!(values(row.maximum), card.maximum, "{name}");
            assert_eq!(
                [3, 2, 0, 1, 4, 5].map(|i| row.spell_uses[i].to_string()),
                card.uses,
                "{name}"
            );
        }
    }
}

#[test]
#[ignore = "requires original assets and PAL3_ENDING_FLOW_TRACE"]
fn result_publication_and_persistent_settlement_match_complete_pc_frames() {
    use common::store_ext::StoreExt2;
    let path = std::env::var("PAL3_ENDING_FLOW_TRACE").expect("PAL3_ENDING_FLOW_TRACE");
    let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(trace.cases.len(), 33);
    assert_eq!(
        trace
            .cases
            .iter()
            .map(|row| row.frames.len())
            .sum::<usize>(),
        1036
    );
    let data = load_settlement_data();
    let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let text = vfs
        .read_to_end_from_gbk("/basedata/basedata/datascript/lang.txt")
        .unwrap();
    let gains = GainLabels::parse(&text).unwrap();
    let rewards = RewardLabels::parse(&text).unwrap();
    for row in trace.cases {
        let (mut state, battle) = row.prepare(&data);
        let (outcome, plan) = row.publish(&battle, &state, &data, &gains, &rewards);
        let mut lifecycle = StoryBattleLifecycle::default();
        let enemies = std::array::from_fn(|i| row.enemies.get(i).copied().unwrap_or(0) as i32);
        let id = if row.phase == 4 {
            lifecycle
                .request_encounter(1, enemies, true, Opening::Normal)
                .unwrap()
        } else {
            lifecycle.request(enemies, true).unwrap()
        };
        lifecycle.begin(id).unwrap();
        let report = plan.report().clone();
        let commit = || plan.commit(&mut state).map(|_| ());
        if row.phase == 4 {
            lifecycle.escape_encounter(id, commit).unwrap();
            assert!(
                lifecycle
                    .escape_encounter::<()>(id, || panic!("duplicate escape"))
                    .is_err()
            );
        } else {
            lifecycle.finish_presentation(id, outcome).unwrap();
            lifecycle.settle(id, commit).unwrap();
            assert!(
                lifecycle
                    .settle::<()>(id, || panic!("duplicate result"))
                    .is_err()
            );
        }
        row.check(&state, &data, &report);
        assert!(lifecycle.take_return(id).unwrap().is_some());
        assert!(!matches!(lifecycle.take_return(id), Ok(Some(_))));
    }
}
