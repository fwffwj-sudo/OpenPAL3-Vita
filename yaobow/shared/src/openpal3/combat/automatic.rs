//! Attack choices from 0x4d8af0. Party recovery runs first when +56c is set.
//! Failure keeps the caller ready and preserves every unsuccessful RNG draw.
use super::{
    CombatRng, battle::PhysicalActor, loot::BattleBag, magic::SpellTargets,
    party_support::catalog_row, tactics::Tactics, timeline::ACTOR_SLOTS,
};
use crate::openpal3::{loaders::stats::StatsData, states::magic::MagicState};

type Roster = [Option<PhysicalActor>; ACTOR_SLOTS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Confused,
    Berserk,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Order {
    Attack(usize),
    Cast {
        id: u32,
        rank: u8,
        targets: SpellTargets,
    },
    Throw {
        id: u32,
        targets: SpellTargets,
    },
}

/// 0x4d7100 creates an area opportunity for every eligible slot. Values
/// 0/40/60/80 at +d60 are equivalent for this test. +690 starts at 100.
#[derive(Clone, Copy, Debug)]
pub(super) struct AttackPriorities {
    pub area: i32,
    pub single: [i32; ACTOR_SLOTS],
    pending: Option<u64>,
    locked: bool,
    single_pending: [Option<u64>; ACTOR_SLOTS],
    single_locked: [bool; ACTOR_SLOTS],
}

impl Default for AttackPriorities {
    fn default() -> Self {
        Self {
            area: 0,
            single: [100; ACTOR_SLOTS],
            pending: None,
            locked: false,
            single_pending: [None; ACTOR_SLOTS],
            single_locked: [false; ACTOR_SLOTS],
        }
    }
}

impl AttackPriorities {
    pub(super) fn refresh(&mut self, actors: &Roster, active: impl Fn(u64) -> bool) {
        let injured = actors[5..]
            .iter()
            .flatten()
            .filter(|a| {
                let v = &a.vitals;
                v.current.hp != v.maximum.hp
                    && (v.current.hp < v.maximum.hp / 2 || v.current.hp > v.maximum.hp)
            })
            .count();
        for (i, a) in actors.iter().enumerate() {
            if a.is_some()
                && let Some(id) = self.single_pending[i]
            {
                self.single_locked[i] = active(id);
                if self.single_locked[i] {
                    self.single[i] = 100;
                } else {
                    self.single_pending[i] = None;
                }
            }
        }
        let was_locked = self.locked;
        self.pending = self.pending.filter(|&id| active(id));
        self.locked = self.pending.is_some();
        self.area = if self.locked || was_locked {
            100
        } else {
            match injured {
                0 | 1 => 0,
                2 => 40,
                3 => 60,
                _ => 80,
            }
        };
    }

    pub(super) fn register(&mut self, key: AttackKey, id: u64) {
        match key {
            AttackKey::Area => self.pending = Some(id),
            AttackKey::Single(slot) => self.single_pending[slot] = Some(id),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum AttackKey {
    Area,
    Single(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Attack,
    Magic,
    Skill,
    Item,
}
const AREA: [Method; 3] = [Method::Magic, Method::Skill, Method::Item];
const SINGLE: [Method; 4] = [Method::Attack, Method::Magic, Method::Skill, Method::Item];

struct Options<'a> {
    actors: &'a Roster,
    source: usize,
    caster: &'a PhysicalActor,
    control: Option<Control>,
    flags: Tactics,
    rest: [bool; ACTOR_SLOTS],
    magic: &'a MagicState,
    data: &'a StatsData,
    bag: &'a BattleBag,
    available: &'a dyn Fn(u32) -> bool,
}

impl Options<'_> {
    fn allowed(&self, method: Method) -> bool {
        if method == Method::Attack {
            return self.flags.allows_attack(self.control.is_some());
        }
        match self.control {
            Some(Control::Berserk) => false,
            Some(Control::Confused) => true,
            None => match method {
                Method::Magic => self.flags.magic,
                Method::Skill => self.flags.skill,
                Method::Item => self.flags.item,
                Method::Attack => unreachable!(),
            },
        }
    }

    // 0x4f3570 and 0x4f3620 test the enabled byte, even when a removal
    // has already made the actor ineligible for direct selection.
    fn mean_hp(&self, maximum: bool) -> i32 {
        let mut count = 0;
        let mut sum = 0i32;
        for enemy in self.actors[5..]
            .iter()
            .flatten()
            .filter(|a| a.vitals.enabled)
        {
            count += 1;
            sum = sum.wrapping_add(if maximum {
                enemy.vitals.maximum.hp
            } else {
                enemy.vitals.current.hp
            });
        }
        sum.checked_div(count).unwrap_or(0)
    }

    fn cast(
        &self,
        skill: bool,
        area: bool,
        reference: i32,
        targets: SpellTargets,
    ) -> Option<Order> {
        if !skill && self.caster.silenced() {
            return None;
        }
        let current = &self.caster.vitals.current;
        let mut best = None;
        let mut distance = u32::MAX;
        // 0x4f5070 scans the six spell rows. 0x4f57a0 instead scans the
        // learned skill slots. Injected party skills can belong to other roles.
        for row in 0..if skill { 1 } else { 6 } {
            for spell in self.data.magics() {
                if spell.kind != if skill { 0 } else { 2 }
                    || spell.target_mode != if area { 4 } else { 3 }
                    || if skill {
                        spell.base_effect >= 0 || spell.qi_cost > current.qi
                    } else {
                        spell.mp_cost > current.mp || catalog_row(spell) != row
                    }
                {
                    continue;
                }
                let Some(progress) = self.magic.progress(self.source as i32, spell.id) else {
                    continue;
                };
                if !(self.available)(spell.id) {
                    continue;
                }
                let amount = i32::from(spell.base_effect);
                // A skill is compared signed but the next incumbent is
                // the magnitude gap. This is not a normal minimum search.
                if (if skill { amount } else { amount.abs() }).abs_diff(reference) < distance {
                    distance = amount.abs().abs_diff(reference);
                    best = Some(Order::Cast {
                        id: spell.id,
                        rank: if skill { 1 } else { progress.level.min(3) + 1 },
                        targets,
                    });
                }
            }
        }
        best
    }

    fn try_method(
        &self,
        method: Method,
        target: Option<usize>,
        rng: &mut CombatRng,
    ) -> Option<Order> {
        if !self.allowed(method) || !self.caster.vitals.enabled {
            return None;
        }
        let area = target.is_none();
        let skill = method == Method::Skill;
        let (hp, targets) = match target {
            Some(slot) => {
                let victim = self.actors[slot].as_ref()?;
                if !victim.vitals.enabled {
                    return None;
                }
                if method == Method::Attack {
                    // 0x4d9740 tests enabled, hidden and displacement,
                    // without a positive HP check. Mirror alone is legal.
                    return (slot != self.source && !victim.fire_hidden() && self.rest[slot])
                        .then_some(Order::Attack(slot));
                }
                if victim.vitals.current.hp <= 0 {
                    return None;
                }
                (victim.vitals.current.hp, SpellTargets::Single(slot))
            }
            None => {
                let mean = self.mean_hp(skill);
                if method != Method::Item && mean <= 0 {
                    return None;
                }
                let mask = std::array::from_fn(|i| {
                    i >= 5 && self.actors[i].as_ref().is_some_and(|a| !a.vitals.removed)
                });
                (mean, SpellTargets::Group(mask))
            }
        };
        // Both skill modes and single-item selection draw before looking
        // through the available skills and stacks, even if they are empty.
        let reference = if skill || (method == Method::Item && !area) {
            rng.next_u15() as i32 % hp
        } else {
            hp
        };
        if method == Method::Item {
            if self.caster.item_sealed() {
                return None;
            }
            let id =
                self.bag
                    .attack_item(self.data, area, reference, self.caster.vitals.maximum.hp)?;
            return (self.available)(id).then_some(Order::Throw { id, targets });
        }
        self.cast(skill, area, reference, targets)
    }

    fn confused(&self, rng: &mut CombatRng) -> Option<Order> {
        // The native loop breaks on a *removed* non-self slot and then
        // rejects it. Otherwise only the 1024th sample is considered.
        let mut slot = 0;
        for _ in 0..1024 {
            slot = rng.next_u15() as usize % ACTOR_SLOTS;
            if slot != self.source && self.actors[slot].as_ref().is_some_and(|v| v.vitals.removed) {
                return None;
            }
        }
        if self.actors[slot].as_ref()?.vitals.removed {
            return None;
        }
        let branch = (rng.next_u15() % 11) as usize;
        if branch < 3 {
            self.try_method(AREA[branch], None, rng)
        } else {
            let index = match branch {
                3 | 10 => 0,
                4 | 7 => 1,
                5 | 8 => 2,
                _ => 3,
            };
            self.try_method(SINGLE[index], Some(slot), rng)
        }
    }

    fn scan(
        &self,
        cache: &AttackPriorities,
        rng: &mut CombatRng,
    ) -> Option<(Order, Option<AttackKey>)> {
        if self.control == Some(Control::Confused) {
            return self.confused(rng).map(|order| (order, None));
        }
        for (i, victim) in self.actors.iter().enumerate() {
            if victim
                .as_ref()
                .is_none_or(|a| !a.vitals.enabled || a.vitals.removed)
            {
                continue;
            }
            if cache.area < 100
                && let Some(order) = AREA.into_iter().find_map(|m| self.try_method(m, None, rng))
            {
                // 0x4d9d00 does not write a handle. 0x4da350 and
                // 0x4da900 both write to the area entry at +d64.
                let key = match order {
                    Order::Throw { .. } => Some(AttackKey::Area),
                    Order::Cast { id, .. } if self.data.magic(id)?.kind == 0 => {
                        Some(AttackKey::Area)
                    }
                    _ => None,
                };
                return Some((order, key));
            }
            // First the cached proposal, then the unconditional enemy
            // fallback. Berserk also rolls for the source itself.
            for (pass, candidate) in [i >= 5 && cache.single[i] < 100, i >= 5]
                .into_iter()
                .enumerate()
            {
                if (candidate
                    || (self.control == Some(Control::Berserk) && rng.next_u15() % 10 >= 8))
                    && let Some(order) = SINGLE
                        .into_iter()
                        .find_map(|m| self.try_method(m, Some(i), rng))
                {
                    return Some((order, (pass == 0).then_some(AttackKey::Single(i))));
                }
            }
        }
        None
    }
}

pub(super) fn select(
    actors: &Roster,
    source: usize,
    control: Option<Control>,
    rest: [bool; ACTOR_SLOTS],
    rng: &mut CombatRng,
    magic: &MagicState,
    data: &StatsData,
    bag: &BattleBag,
    available: impl Fn(u32) -> bool,
    flags: Tactics,
    cache: &AttackPriorities,
) -> Option<(Order, Option<AttackKey>)> {
    let caster = actors.get(source)?.as_ref()?;
    Options {
        actors,
        source,
        caster,
        control,
        flags,
        rest,
        magic,
        data,
        bag,
        available: &available,
    }
    .scan(cache, rng)
}

#[cfg(test)]
pub(super) fn choose(
    actors: &Roster,
    source: usize,
    control: Control,
    rest: [bool; ACTOR_SLOTS],
    rng: &mut CombatRng,
    magic: &MagicState,
    data: &StatsData,
    bag: &BattleBag,
    available: impl Fn(u32) -> bool,
) -> Option<Order> {
    select(
        actors,
        source,
        Some(control),
        rest,
        rng,
        magic,
        data,
        bag,
        available,
        Tactics::default(),
        &AttackPriorities::default(),
    )
    .map(|(order, _)| order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        combat::{battle::BattleState, timeline::Opening},
        states::{
            inventory::InventoryState,
            stats::{Attributes, Resources},
        },
    };
    use common::store_ext::StoreExt2;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Debug, Deserialize)]
    struct Choice {
        case: String,
        flags: [u8; 6],
        active: Vec<usize>,
        skills: Vec<u32>,
        spells: Vec<u32>,
        bag: Vec<(u32, i32)>,
        seed: u32,
        health: Vec<(usize, i32)>,
        inactive: Vec<usize>,
        removed: Vec<usize>,
        effects: Vec<(usize, usize)>,
        distances: Vec<(usize, f32)>,
        mp: i32,
        qi: i32,
        cache: Vec<(i32, i32)>,
        scores: Vec<i32>,
        direct: bool,
        command: Option<[i32; 4]>,
        draws: u32,
        end: u32,
    }

    fn actor(hp: i32) -> PhysicalActor {
        PhysicalActor::new(
            20,
            Attributes {
                hp,
                qi: 100,
                mp: 1000,
                speed: 8,
                ..Default::default()
            },
            Resources {
                hp,
                qi: 100,
                mp: 500,
            },
        )
    }

    fn packet(order: Order) -> [i32; 4] {
        let (op, id, targets) = match order {
            Order::Attack(i) => return [0x103, 0, 0, i as i32],
            Order::Cast { id, targets, .. } => (if id < 4100 { 0x105 } else { 0x104 }, id, targets),
            Order::Throw { id, targets } => (0x106, id, targets),
        };
        [
            op,
            id as i32,
            0,
            match targets {
                SpellTargets::Single(i) => i as i32,
                SpellTargets::Group(_) => -1,
            },
        ]
    }

    impl Choice {
        fn replay(&self, data: &StatsData) -> (Option<[i32; 4]>, u32, u32) {
            let mut save = json!({"learned":[{}, {}, {}, {}, {}]});
            for &id in self.skills.iter().chain(self.spells.iter()) {
                save["learned"][0][id.to_string()] = json!({"level":0,"uses":0});
            }
            let magic = serde_json::from_value(save).unwrap();
            let mut inventory = InventoryState::default();
            for &(id, count) in &self.bag {
                inventory.add_stack(id, count);
            }
            let mut actors = std::array::from_fn(|_| None);
            for &i in &self.active {
                let mut a = actor(match i {
                    0 => 10000,
                    1..=4 => 100,
                    _ => 28,
                });
                a.vitals.enabled = !self.inactive.contains(&i);
                a.vitals.removed = self.removed.contains(&i);
                actors[i] = Some(a);
            }
            let mut b = BattleState::new(actors, Opening::PartyReady, self.seed, 0);
            b.tactics[0] = Tactics::from_battle(self.flags);
            b.item_bag.load(&inventory, data);
            let resources = &mut b.actor_mut_for_test(0).vitals.current;
            resources.mp = self.mp;
            resources.qi = self.qi;
            for &(i, hp) in &self.health {
                b.actor_mut_for_test(i).vitals.current.hp = hp;
            }
            for &(i, condition) in &self.effects {
                b.apply_party_condition(i, condition, true);
            }
            // The PC harness seeds 0x5dfdec after applying statuses.
            // In particular, the sleep-duration roll precedes this capture.
            b.seed_decision_for_test(self.seed);
            b.refresh_enemy_priorities();
            for &(i, score) in &self.cache {
                if i == -1 {
                    b.attack_priorities.area = score;
                } else {
                    b.attack_priorities.single[i as usize] = score;
                }
            }
            let mut scores = vec![b.attack_priorities.area];
            scores.extend(self.active.iter().map(|&i| b.attack_priorities.single[i]));
            assert_eq!(scores, self.scores, "{} {:?}", self.case, self.health);
            let mut rest = [true; ACTOR_SLOTS];
            for &(i, distance) in &self.distances {
                rest[i] = distance <= 13.;
            }
            let command = b.choose_party_action(0, rest, &magic, data, |_| true, self.direct);
            (command.map(packet), b.rng().draws(), b.rng().state())
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_TACTICS_TRACE from pal3_tactics_probe.py"]
    fn pc_tactics_automatic_commands_and_rng() {
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        #[derive(Deserialize)]
        struct Frame {
            area: [u64; 3],
            single: [u64; 3],
            queued: usize,
            ticket: u64,
        }
        #[derive(Deserialize)]
        struct Life {
            id: u32,
            flags: [u8; 6],
            forced99: bool,
            command: [i32; 4],
            draws: u32,
            end: u32,
            frames: [Frame; 6],
        }
        #[derive(Deserialize)]
        struct Trace {
            choices: Vec<Choice>,
            cache: Vec<Life>,
        }
        let trace: Trace = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_TACTICS_TRACE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(trace.choices.len() >= 825);
        assert_eq!(trace.cache.len(), 11);
        for life in &trace.cache {
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(actor(10000));
            actors[5] = Some(actor(28));
            let mut b = BattleState::new(actors, Opening::PartyReady, 1, 0);
            b.tactics[0] = Tactics::from_battle(life.flags);
            let mut save = json!({"learned":[{}, {}, {}, {}, {}]});
            if life.id >= 6000 {
                let mut bag = InventoryState::default();
                bag.add_stack(life.id, 1);
                b.item_bag.load(&bag, &data);
            } else if life.id != 0 {
                save["learned"][0][life.id.to_string()] = json!({"level":0,"uses":0});
            }
            let magic = serde_json::from_value(save).unwrap();
            b.refresh_enemy_priorities();
            if life.forced99 {
                b.attack_priorities.single[5] = 99;
            }
            let mut live = None;
            for (i, frame) in life.frames.iter().enumerate() {
                match i {
                    1 => {
                        let command = b
                            .choose_party_action(
                                0,
                                [true; ACTOR_SLOTS],
                                &magic,
                                &data,
                                |_| true,
                                true,
                            )
                            .unwrap();
                        assert_eq!(packet(command), life.command);
                        assert_eq!((b.rng().draws(), b.rng().state()), (life.draws, life.end));
                        live = Some(1u64);
                        b.register_party_order(1);
                    }
                    2 | 4 | 5 => b.refresh_priorities(|id| Some(id) == live),
                    3 => live = None,
                    _ => {}
                }
                let a = b.attack_priorities;
                assert_eq!(
                    (usize::from(live.is_some()), live.unwrap_or_default()),
                    (frame.queued, frame.ticket)
                );
                assert_eq!(
                    [
                        a.area as u64,
                        a.pending.unwrap_or_default(),
                        u64::from(a.locked)
                    ],
                    frame.area,
                    "area {} @ {i}",
                    life.id
                );
                assert_eq!(
                    [
                        a.single[5] as u64,
                        a.single_pending[5].unwrap_or_default(),
                        u64::from(a.single_locked[5])
                    ],
                    frame.single,
                    "single {} @ {i}",
                    life.id
                );
            }
        }
        let mut mismatches = vec![];
        for (index, row) in trace.choices.iter().enumerate() {
            let actual = row.replay(&data);
            let expected = (row.command, row.draws, row.end);
            if actual != expected {
                if mismatches.len() < 15 {
                    eprintln!(
                        "#{index} {} {:?} {:?} {:?} -> {:?} vs {:?}",
                        row.case, row.flags, row.effects, row.spells, actual, expected
                    );
                }
                mismatches.push(index);
            }
        }
        assert!(
            mismatches.is_empty(),
            "{} mismatches: {mismatches:?}",
            mismatches.len()
        );
        eprintln!(
            "Checked {} original party decisions and RNG",
            trace.choices.len()
        );
    }
}
