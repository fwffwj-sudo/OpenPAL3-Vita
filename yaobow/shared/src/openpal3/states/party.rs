use serde::{Deserialize, Serialize};

const ROLE_COUNT: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartyState {
    members: [bool; ROLE_COUNT],
    formation_slots: [u8; ROLE_COUNT],
}

impl Default for PartyState {
    fn default() -> Self {
        // Native new-game initialization at PAL3unpacked.exe 0x4092da.
        Self {
            members: [true, false, false, false, false],
            formation_slots: [3, 5, 1, 2, 4],
        }
    }
}

impl PartyState {
    pub fn contains(&self, role_id: i32) -> bool {
        self.members.get(role_id as usize).copied().unwrap_or(false)
    }

    pub fn members(&self) -> impl Iterator<Item = i32> + '_ {
        self.members
            .iter()
            .enumerate()
            .filter_map(|(role, &member)| member.then_some(role as i32))
    }

    pub fn formation_slot(&self, role_id: i32) -> Option<u8> {
        self.formation_slots.get(role_id as usize).copied()
    }

    /// 0x4ed800 writes the final positions together. A battle shuffle can
    /// use the sixth position and can move a fallen member.
    pub(crate) fn apply_battle_formation(&mut self, slots: [Option<u8>; ROLE_COUNT]) -> bool {
        let mut next = self.formation_slots;
        for (role, slot) in slots.into_iter().enumerate() {
            if let Some(slot) = slot {
                if !self.members[role] || !(1..=6).contains(&slot) {
                    return false;
                }
                next[role] = slot;
            }
        }
        for (role, slot) in slots.into_iter().enumerate() {
            if let Some(slot) = slot
                && self
                    .members()
                    .any(|id| id as usize != role && next[id as usize] == slot)
            {
                return false;
            }
        }
        self.formation_slots = next;
        true
    }

    pub fn place_member(&mut self, role_id: i32, slot: u8) -> bool {
        if !self.contains(role_id) || !(1..=ROLE_COUNT as u8).contains(&slot) {
            return false;
        }
        let role = role_id as usize;
        let other = self.members().find(|&other| {
            other != role_id && self.formation_slots[other as usize] == slot
        });
        if let Some(other) = other {
            self.formation_slots[other as usize] = self.formation_slots[role];
        }
        self.formation_slots[role] = slot;
        true
    }

    pub fn set_in_team(&mut self, role_id: i32, joined: bool) -> bool {
        let role = role_id as usize;
        if role >= ROLE_COUNT {
            return false;
        }

        // InTeam (0x4351a0) only allocates a slot on an absent -> present edge.
        if joined && !self.members[role] {
            for slot in 1..=6 {
                let occupied = self
                    .members
                    .iter()
                    .enumerate()
                    .any(|(other, &member)| member && self.formation_slots[other] == slot);
                if !occupied {
                    self.formation_slots[role] = slot;
                    break;
                }
            }
        }
        self.members[role] = joined;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_battle_positions_apply_as_a_set_including_the_center() {
        let mut party = PartyState::default();
        party.set_in_team(1, true);
        party.set_in_team(2, true);
        let original = party.formation_slots;
        for invalid in [
            [Some(6), Some(0), None, None, None],
            [Some(6), Some(7), None, None, None],
            [Some(6), Some(6), None, None, None],
            [Some(6), Some(2), None, None, None],
            [Some(6), None, None, Some(3), None],
        ] {
            assert!(!party.apply_battle_formation(invalid));
            assert_eq!(party.formation_slots, original);
        }
        assert!(!party.place_member(0, 6));
        assert!(party.apply_battle_formation([Some(1), Some(6), Some(3), None, None]));
        assert_eq!(party.formation_slots, [1, 6, 3, 2, 4]);
        assert_eq!(party.members().collect::<Vec<_>>(), vec![0, 1, 2]);
    }

    #[test]
    fn joining_allocates_first_free_slot_without_reordering_members() {
        let mut party = PartyState::default();
        assert_eq!(party.members().collect::<Vec<_>>(), vec![0]);

        for role in [4, 2, 1, 3] {
            assert!(party.set_in_team(role, true));
        }
        assert_eq!(party.members().collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
        assert_eq!(party.formation_slots, [3, 4, 2, 5, 1]);
        assert!(party.set_in_team(4, true));
        assert_eq!(party.formation_slot(4), Some(1));
    }

    #[test]
    fn leaving_retains_slot_but_rejoining_allocates_it_again() {
        let mut party = PartyState::default();
        party.set_in_team(1, true);
        party.set_in_team(1, false);
        assert!(!party.contains(1));
        assert_eq!(party.formation_slot(1), Some(1));

        party.set_in_team(2, true);
        party.set_in_team(1, true);
        assert_eq!(party.formation_slot(2), Some(1));
        assert_eq!(party.formation_slot(1), Some(2));

        for role in [0, 1, 2] {
            party.set_in_team(role, false);
        }
        assert_eq!(party.members().count(), 0);
    }

    #[test]
    fn invalid_role_ids_do_not_change_membership_or_slots() {
        let mut party = PartyState::default();
        for role in [-1, 5, 6, i32::MIN, i32::MAX] {
            assert!(!party.set_in_team(role, true));
            assert!(!party.contains(role));
            assert_eq!(party.formation_slot(role), None);
        }
        assert_eq!(party.members().collect::<Vec<_>>(), vec![0]);
        assert_eq!(party.formation_slots, [3, 5, 1, 2, 4]);
    }
}
