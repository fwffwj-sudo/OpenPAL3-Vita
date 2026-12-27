//! PAL3 1.04 teaching order and per-character rates. See docs/reverse/VOYAGE.md.
use super::persistent_state::{Formula, PersistentState};
use crate::openpal3::{combat::CombatRng, loaders::stats::StatsData};

// 0x487480 + 0x40931c. Order matters both for the menu and the rate columns.
// Columns are Jing Tian, Xue Jian, Long Kui, Zi Xuan and Chang Qing.
const CATALOG: [(u32, [f32; 5]); 8] = [
    (6202, [0.60, 0.80, 0.40, 0.40, 0.40]),
    (6204, [0.40, 0.20, 0.20, 0.40, 0.40]),
    (6210, [0.05, 0.20, 0.05, 0.10, 0.05]),
    (6206, [0.40, 0.40, 0.80, 0.60, 0.40]),
    (6223, [0.20, 0.10, 0.10, 0.40, 0.20]),
    (6230, [0.90, 1.00, 0.90, 0.90, 0.90]),
    (6224, [0.20, 0.10, 0.10, 0.20, 0.40]),
    (6208, [0.05, 0.05, 0.20, 0.10, 0.05]),
];

impl Formula {
    pub(crate) fn next_percent(self, product: u32) -> i32 {
        let Some((_, rates)) = CATALOG.iter().find(|(id, _)| *id == product) else {
            return 0;
        };
        let Some(&initial) = rates.get(self.learner as usize) else {
            return 0;
        };
        // 0x48d040 writes an f32 after *each* attempt, before the draw.
        // Replay the Beta 72 counter, including this prospective attempt.
        // Even 0.05 reaches the clamp in fewer than 100 additions.
        let mut rate = initial;
        for _ in 0..=self.practice.min(99) {
            rate = (rate + 0.01).min(1.);
        }
        (f64::from(rate) * 100.) as i32
    }
}

fn threshold(percent: i32) -> u32 {
    // 0x48cfb0 truncates the percentage, then stores f32 before FISTP.
    (percent as f32 * 10.24).round_ties_even() as u32
}

impl PersistentState {
    pub(crate) fn known_formulas(&self) -> impl Iterator<Item = u32> + '_ {
        CATALOG.iter().map(|&(id, _)| id).filter(|id| self.formulas.contains_key(id))
    }

    pub(crate) fn can_learn_formula(&self, learner: i32) -> bool {
        self.party().contains(learner)
            && self.known_formulas().filter(|id| self.formulas[id].learner == learner).count() < 6
    }

    pub(crate) fn learn_formula(&mut self, id: u32, learner: i32) -> bool {
        if !CATALOG.iter().any(|&(product, _)| product == id)
            || self.formulas.contains_key(&id)
            || !self.can_learn_formula(learner)
        {
            return false;
        }
        self.formulas.insert(id, Formula { learner, practice: 0 });
        true
    }

    pub(crate) fn formula_chance(&self, id: u32) -> i32 {
        self.formulas.get(&id).map_or(0, |f| f.next_percent(id))
    }

    pub(crate) fn compound(&mut self, data: &StatsData, id: u32, rng: &mut CombatRng) -> i32 {
        let Some(&known) = self.formulas.get(&id) else { return -1 };
        let Some(parts) = data.formula(id) else { return -1 };
        let percent = known.next_percent(id);
        if !self.party().contains(known.learner) || data.item(id).is_none() || percent == 0 {
            return -1;
        }
        if self.inventory().quantity(id) >= super::inventory::STACK_LIMIT {
            return -2;
        }
        // Keep Beta 72's transaction semantics even for the distinct third
        // ingredient of 6230 and adjacent stacks removed by the same attempt.
        for &part in parts {
            let need = parts.iter().filter(|&&p| p == part).count() as i32;
            if self.inventory().quantity(part) < need {
                return -3;
            }
        }
        self.formulas.get_mut(&id).unwrap().practice = known.practice.saturating_add(1);
        let success = (rng.next_u15() & 1023) < threshold(percent);
        for &part in parts {
            self.inventory_mut().remove_one(part);
        }
        if success {
            self.inventory_mut().add_stack(id, 1);
        }
        i32::from(success)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_rates_replay_native_rounding_and_cap() {
        for ((id, _), first) in CATALOG.into_iter().zip([
            [61, 81, 40, 40, 40],
            [40, 21, 21, 40, 40],
            [6, 21, 6, 10, 6],
            [40, 40, 81, 61, 40],
            [21, 10, 10, 40, 21],
            [90, 100, 90, 90, 90],
            [21, 10, 10, 21, 40],
            [6, 6, 21, 10, 6],
        ]) {
            for (role, percent) in first.into_iter().enumerate() {
                let mut f = Formula { learner: role as i32, practice: 0 };
                assert_eq!(f.next_percent(id), percent, "{id} {role}");
                f.practice = u16::MAX;
                assert_eq!(f.next_percent(id), 100);
            }
        }
        assert_eq!([6, 10, 21, 61, 100].map(threshold), [61, 102, 215, 625, 1024]);
    }

    #[test]
    fn formula_limit_is_per_learner_and_menu_uses_catalog_order() {
        let mut state = PersistentState::new(String::new());
        assert!(!state.learn_formula(6202, 1));
        assert!(!state.learn_formula(6201, 0));
        for id in [6224, 6208, 6202, 6206, 6210, 6230] {
            assert!(state.learn_formula(id, 0));
        }
        assert!(!state.learn_formula(6204, 0));
        state.party_mut().set_in_team(1, true);
        assert!(!state.learn_formula(6202, 1));
        assert!(state.learn_formula(6204, 1));
        assert!(state.learn_formula(6223, 1));
        assert_eq!(state.known_formulas().collect::<Vec<_>>(), CATALOG.map(|row| row.0));
    }
}
