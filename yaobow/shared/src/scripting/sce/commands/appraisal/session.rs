use super::ITEMS;
use crate::openpal3::{loaders::stats::StatsData, states::persistent_state::PersistentState};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Phase {
    #[default]
    Prompt,
    Study,
    Compare,
    AimLens,
    Inspect(bool),
    Verdict(bool),
    Result(Outcome),
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Wrong,
    Timeout,
    Won,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Confirm,
    Cancel,
    Browse(usize),
    Side(bool),
    Lens,
}

#[derive(Debug, Clone)]
pub(super) struct Session {
    pub phase: Phase,
    pub round: usize,
    pub genuine_right: bool,
    pub selected: Option<bool>,
    pub completed: [bool; ITEMS.len()],
    pub lenses: u8,
    pub seconds: u32,
    elapsed: Option<f64>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            phase: Phase::Prompt,
            round: 0,
            genuine_right: false,
            selected: None,
            completed: [false; ITEMS.len()],
            lenses: 3,
            seconds: 60,
            elapsed: None,
        }
    }
}

impl Session {
    // PAL3 0x5267a1..0x526851. Paused overlays defer the check, but do
    // not reset the start tick. A late frame consumes at most one second.
    pub fn tick(&mut self, delta: f32) -> bool {
        if let Some(time) = &mut self.elapsed
            && delta.is_finite()
            && delta > 0.
        {
            *time += f64::from(delta);
        }
        if !matches!(self.phase, Phase::Compare | Phase::AimLens) {
            return false;
        }
        if (*self.elapsed.get_or_insert(0.) * 1000.).floor() <= 1000. {
            return false;
        }
        self.elapsed = None;
        if self.seconds == 0 {
            self.phase = Phase::Result(Outcome::Timeout);
            return true;
        }
        self.seconds -= 1;
        false
    }

    fn compare(&mut self, index: usize, place: impl FnOnce() -> bool) {
        self.round = index;
        self.genuine_right = place();
        self.selected = None;
        self.phase = Phase::Compare;
    }

    // Only unfinished objects can be selected. Placement is drawn afresh
    // whenever the comparison loads, including a re-selection of this pair.
    pub fn act(&mut self, action: Action, place: impl FnOnce() -> bool) -> bool {
        use Action::*;
        use Phase::*;

        match (self.phase, action) {
            (Prompt, Cancel) => self.phase = Closed,
            (Prompt, Confirm) => self.phase = Study,
            (Study, Browse(i)) if i < ITEMS.len() => self.round = i,
            (Study, Confirm) => self.compare(0, place),
            (Compare, Browse(i))
                if self.selected.is_none() && self.completed.get(i) == Some(&false) =>
            {
                self.compare(i, place);
            }
            (Compare, Side(right)) => {
                self.selected = (self.selected != Some(right)).then_some(right);
            }
            (Compare, Cancel) if self.selected.is_some() => self.selected = None,
            (Compare, Confirm) => {
                let Some(right) = self.selected.take() else {
                    return false;
                };
                self.phase = Verdict(right == self.genuine_right);
            }
            (Compare, Lens) if self.lenses > 0 => self.phase = AimLens,
            (AimLens, Cancel | Lens) | (Inspect(_), Cancel | Confirm) => self.phase = Compare,
            (AimLens, Side(right)) => {
                self.lenses -= 1;
                self.phase = Inspect(right);
            }
            (Verdict(false), Confirm) => self.phase = Result(Outcome::Wrong),
            (Verdict(true), Confirm) => {
                self.completed[self.round] = true;
                let next = (1..ITEMS.len())
                    .map(|offset| (self.round + offset) % ITEMS.len())
                    .find(|&i| !self.completed[i]);
                if let Some(index) = next {
                    self.compare(index, place);
                } else {
                    self.phase = Result(Outcome::Won);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn score(&self) -> u32 {
        // 0x527704 walks table order even when the player answers out of order.
        let mut points = 80;
        for (i, &passed) in self.completed.iter().enumerate() {
            if passed {
                points = 2 * (points + 10 * i as u32);
            }
        }
        points + u32::from(self.lenses) * 40
    }

    pub fn rewards(&self) -> impl Iterator<Item = u32> + '_ {
        // 0x5291da copies pairs to +0x1b34. 0x526e95 starts one DWORD
        // later at +0x1b38, so the prize is the counterfeit, not the answer.
        // Both checkbox handlers (0x526ce7, 0x526d9e) provisionally test
        // placement == 0. Only Confirm replaces this bit with the verdict.
        // On timeout the award loop reads this bit, the score also requires
        // completion (+0x3aa5). This does not count as a correct answer.
        let pending = self.phase == Phase::Result(Outcome::Timeout)
            && self.selected.is_some()
            && !self.genuine_right;
        ITEMS
            .iter()
            .enumerate()
            .filter_map(move |(i, &(_, fake, _, _))| {
                (self.completed[i] || (pending && i == self.round)).then_some(fake)
            })
    }

    pub fn apply_story(
        &mut self,
        action: Action,
        state: &mut PersistentState,
        data: &StatsData,
        place: impl FnOnce() -> bool,
    ) -> bool {
        if self.phase == Phase::Prompt && state.appraisal_attempted() {
            return false;
        }
        if action == Action::Confirm
            && let Phase::Result(result) = self.phase
        {
            for id in self.rewards() {
                if !state.grant_world_item(id as i32, data) {
                    log::warn!("PAL3 appraisal reward {id} missing from item table");
                }
            }
            state.finish_appraisal(result == Outcome::Won);
            self.phase = Phase::Closed;
            return true;
        }
        let accepting = self.phase == Phase::Prompt && action == Action::Confirm;
        let changed = self.act(action, place);
        if accepting {
            // 0x527dd6 consumes the story attempt before the exhibit opens.
            state.finish_appraisal(false);
        }
        changed
    }
}
