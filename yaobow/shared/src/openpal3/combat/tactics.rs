//! Per-actor strategy switches. 0x4dd650 edits private checkboxes until
//! confirmation. Only a changed effective strategy emits a 0x10a order.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Tactics {
    pub attack: bool,
    pub magic: bool,
    pub skill: bool,
    pub item: bool,
    pub support_first: bool,
    pub automatic: bool,
}

impl Default for Tactics {
    fn default() -> Self {
        // PAL3 1.04 new-game loop 0x40bdb3..0x40be1b for all five roles.
        Self {
            attack: false,
            magic: false,
            skill: false,
            item: false,
            support_first: true,
            automatic: false,
        }
    }
}

impl Tactics {
    pub(super) fn allows_attack(self, forced: bool) -> bool {
        // 0x4d9779..0x4d97a6. Forced means condition 18 or 19.
        self.attack || forced
    }

    pub(super) fn from_world(mut bytes: [u8; 6]) -> Self {
        bytes.rotate_left(1);
        Self::from_battle(bytes)
    }

    pub(super) fn from_battle(bytes: [u8; 6]) -> Self {
        let [attack, magic, skill, item, support_first, automatic] = bytes.map(|v| v != 0);
        Self {
            attack,
            magic,
            skill,
            item,
            support_first,
            automatic,
        }
    }

    #[cfg(test)]
    pub(super) fn to_battle(self) -> [u8; 6] {
        [
            self.attack,
            self.magic,
            self.skill,
            self.item,
            self.support_first,
            self.automatic,
        ]
        .map(u8::from)
    }

    pub(super) fn to_world(self) -> [u8; 6] {
        [
            self.automatic,
            self.attack,
            self.magic,
            self.skill,
            self.item,
            self.support_first,
        ]
        .map(u8::from)
    }

    pub(super) fn cancel_auto(&mut self) {
        // F5 (0x51323c), 0x4dd81d and 0x4dd8d2 preserve the aggressive checkbox.
        self.automatic = false;
        self.attack = false;
        self.item = false;
        self.skill = false;
        self.magic = false;
    }
}

/// One PC keyboard poll. The caller applies this to all present party members,
/// including disabled ones. Neither F5 nor an empty poll clears pending R/F.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TacticShortcuts {
    pub clear: bool,
    pub repeat: bool,
    pub quick: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TacticsKeys {
    held: [bool; 3],
    counts: [u32; 3],
}

impl TacticsKeys {
    /// Physical key levels in F5, R, F order. 0x4024f0 generates 2 on the
    /// press, 3 while held and 1 on release. 0x40560c feeds only 1 or 3
    /// into the counters, so a tap fires on release and a hold fires once
    /// on its second sample. The input gate is tested after counting.
    pub(super) fn sample(&mut self, keys: [bool; 3], blocked: bool) -> TacticShortcuts {
        for (count, held) in self.counts.iter_mut().zip(self.held) {
            *count = if held { count.wrapping_add(1) } else { 0 };
        }
        self.held = keys;
        let [clear, repeat, quick] = self.counts.map(|count| count == 1 && !blocked);
        // 0x513297 handles R before 0x5132e2 handles F. Both overwrite
        // the other shortcut, and F therefore wins a simultaneous press.
        TacticShortcuts {
            clear,
            repeat: repeat && !quick,
            quick,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TacticOption {
    Attack,
    Item,
    Skill,
    Magic,
    Aggressive,
    Automatic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TacticsMenu {
    initial: Tactics,
    draft: Tactics,
}

impl TacticsMenu {
    pub(super) fn new(initial: Tactics) -> Self {
        Self {
            initial,
            draft: initial,
        }
    }

    pub(super) fn draft(&self) -> Tactics {
        self.draft
    }

    /// One checkbox press (0xd6..=0xdb). A false return selects the
    /// rejection sound. The widget toggles before the original menu runs.
    pub(super) fn toggle(&mut self, option: TacticOption) -> bool {
        use TacticOption::*;
        let next = &mut self.draft;
        match option {
            Automatic if !next.automatic => {
                next.automatic = true;
                next.attack = true;
            }
            Automatic => next.cancel_auto(),
            Attack if next.attack => next.cancel_auto(),
            Attack if next.automatic => next.attack = true,
            Attack => return false,
            Item | Skill | Magic => {
                let selected = match option {
                    Item => &mut next.item,
                    Skill => &mut next.skill,
                    _ => &mut next.magic,
                };
                *selected = next.automatic && !*selected;
                return next.automatic;
            }
            Aggressive if next.automatic => next.support_first = !next.support_first,
            Aggressive => return false,
        }
        true
    }

    /// DC always copies all six flags. Only DB and, while DB is on,
    /// D7..DA participate in the command test. D6 alone is never compared.
    /// Drop the draft on cancel, without copying it to the actor.
    pub(super) fn confirm(self) -> (Tactics, bool) {
        let (a, b) = (self.initial, self.draft);
        let issue = a.automatic != b.automatic
            || b.automatic
                && (a.item != b.item
                    || a.skill != b.skill
                    || a.magic != b.magic
                    || a.support_first != b.support_first);
        (b, issue)
    }
}

#[cfg(test)]
mod tests {
    use super::{TacticOption::*, TacticShortcuts, Tactics, TacticsKeys, TacticsMenu};

    #[test]
    fn defaults_and_auto_master_preserve_the_support_preference() {
        let initial = Tactics::default();
        assert_eq!(initial.to_world(), [0, 0, 0, 0, 0, 1]);
        assert!(!initial.allows_attack(false));
        assert!(initial.allows_attack(true));
        let mut menu = TacticsMenu::new(initial);
        for option in [Attack, Item, Skill, Magic, Aggressive] {
            assert!(!menu.toggle(option));
            assert_eq!(menu.draft(), initial);
        }
        for option in [Automatic, Item, Skill, Magic, Aggressive] {
            assert!(menu.toggle(option));
        }
        let enabled = menu.draft();
        assert_eq!(enabled.to_battle(), [1, 1, 1, 1, 0, 1]);
        assert_eq!(menu.confirm(), (enabled, true));
        for option in [Automatic, Attack] {
            let mut next = TacticsMenu::new(enabled);
            assert!(next.toggle(option));
            assert_eq!(next.draft().to_battle(), [0; 6]);
            assert!(next.confirm().1);
            assert!(next.toggle(Automatic));
            assert_eq!(next.draft().to_battle(), [1, 0, 0, 0, 0, 1]);
        }
    }

    #[test]
    fn unchanged_or_inactive_choices_keep_the_turn() {
        let mut menu = TacticsMenu::new(Tactics::default());
        assert!(menu.toggle(Automatic));
        assert!(menu.toggle(Aggressive));
        assert!(menu.toggle(Automatic));
        let (saved, issue) = menu.confirm();
        assert!(!issue && !saved.support_first);
        let enabled = Tactics {
            attack: true,
            automatic: true,
            ..Tactics::default()
        };
        for option in [Item, Skill, Magic, Aggressive] {
            let mut menu = TacticsMenu::new(enabled);
            assert!(menu.toggle(option));
            assert!(menu.confirm().1);
            assert!(menu.toggle(option));
            assert_eq!(menu.confirm(), (enabled, false));
        }
        let mut menu = TacticsMenu::new(Tactics {
            attack: false,
            ..enabled
        });
        assert!(menu.toggle(Attack));
        assert_eq!(menu.confirm(), (enabled, false));
    }

    use super::super::CombatRng;
    use serde_json::{Value, json};

    fn original() -> Value {
        let path = std::env::var("PAL3_TACTICS_TRACE").expect("PAL3_TACTICS_TRACE");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn shortcuts_fire_after_the_press_and_consume_blocked_edges() {
        let mut keys = TacticsKeys::default();
        let none = TacticShortcuts::default();
        assert_eq!(keys.sample([true; 3], false), none);
        assert_eq!(
            keys.sample([false; 3], false),
            TacticShortcuts {
                clear: true,
                repeat: false,
                quick: true
            }
        );
        assert_eq!(keys.sample([false, true, false], false), none);
        assert_eq!(keys.sample([false, true, false], true), none);
        assert_eq!(keys.sample([false; 3], false), none);
        assert_eq!(keys.sample([false, true, false], false), none);
        assert!(keys.sample([false, true, false], false).repeat);
        assert_eq!(keys.sample([false; 3], false), none);
        let mut tactics = Tactics::from_battle([1; 6]);
        tactics.cancel_auto();
        assert_eq!(tactics, Tactics::default());
    }

    #[test]
    #[ignore = "requires PAL3_TACTICS_TRACE from pal3_tactics_probe.py"]
    fn keyboard_polling_and_per_actor_writes_match_pc() {
        let trace = original();
        let data = &trace["shortcuts"];
        assert_eq!(data["scans"], json!([0x3f, 0x13, 0x21]));
        assert_eq!(data["codes"], json!([0x8e, 0x72, 0x66]));
        assert_eq!(data["indices"], json!([30, 34, 35]));
        let present: Vec<usize> = read(&data["present"]);
        assert!(present.contains(&read(&data["disabled"])));
        let rows = data["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 54);
        let mut frames = 0;
        for (n, row) in rows.iter().enumerate() {
            let mut keys = TacticsKeys::default();
            let mut actors: [[u8; 8]; 6] = read(&row["initial"]);
            for f in row["frames"].as_array().unwrap() {
                let pressed = read::<[u8; 3]>(&f["pressed"]).map(|v| v != 0);
                let scan: [u8; 3] =
                    std::array::from_fn(|i| 2 * u8::from(pressed[i]) + u8::from(keys.held[i]));
                let input = keys.sample(pressed, f["gate"] == 1);
                assert_eq!(f["raw"], json!(scan), "sequence {n}");
                assert_eq!(f["counters"], json!(keys.counts), "sequence {n}");
                for (slot, record) in actors.iter_mut().take(5).enumerate() {
                    if !present.contains(&slot) {
                        continue;
                    }
                    if input.clear {
                        let mut tactics = Tactics::from_battle(record[..6].try_into().unwrap());
                        tactics.cancel_auto();
                        record[..6].copy_from_slice(&tactics.to_battle());
                    }
                    if input.quick || input.repeat {
                        record[6] = u8::from(input.repeat);
                        record[7] = u8::from(input.quick);
                    }
                }
                assert_eq!(f["result"], json!(actors), "sequence {n}");
                frames += 1;
            }
        }
        assert_eq!(frames, 270);
    }

    fn read<T: serde::de::DeserializeOwned>(value: &Value) -> T {
        serde_json::from_value(value.clone()).unwrap()
    }

    #[test]
    #[ignore = "requires PAL3_TACTICS_TRACE from pal3_tactics_probe.py"]
    fn world_defaults_and_battle_transfers_match_pc() {
        let trace = original();
        for (role, slot) in [3, 5, 1, 2, 4].into_iter().enumerate() {
            let mut row = Tactics::default().to_world().to_vec();
            row.push(slot);
            assert_eq!(trace["defaults"][role], json!(row));
        }
        let rows = trace["transfer"].as_array().unwrap();
        assert_eq!(rows.len(), 64);
        for row in rows {
            let ko: usize = read(&row["ko"]);
            assert_eq!(row["mask"][ko], 1);
            for role in 0..5 {
                let initial: [u8; 6] = read(&row["initial"][role]);
                let changed: [u8; 6] = read(&row["changed"][role]);
                let present = row["mask"][role] == 1;
                let incoming = Tactics::from_world(initial).to_battle();
                let end = if present {
                    Tactics::from_battle(changed).to_world()
                } else {
                    initial
                };
                assert_eq!(
                    row["incoming"][role],
                    json!(if present { incoming } else { [0; 6] })
                );
                assert_eq!(row["world"][role], json!(end));
                assert_eq!(
                    row["next"][role],
                    json!(if present { changed } else { [0; 6] })
                );
            }
        }
    }

    fn buttons(t: Tactics) -> [u8; 6] {
        [
            t.attack,
            t.item,
            t.skill,
            t.magic,
            !t.support_first,
            t.automatic,
        ]
        .map(u8::from)
    }

    #[test]
    #[ignore = "requires PAL3_TACTICS_TRACE from pal3_tactics_probe.py"]
    fn native_checkbox_events_confirm_cancel_and_interrupt_match_pc() {
        let trace = original();
        let rows = trace["menus"].as_array().unwrap();
        assert_eq!(rows.len(), 543);
        let mut counts = [0; 4];
        for (n, row) in rows.iter().enumerate() {
            let role: usize = read(&row["role"]);
            let initial = &row["initial"];
            let mut actor: [u8; 6] = read(&initial["flags"]);
            let mut menu = TacticsMenu::new(Tactics::from_battle(actor));
            let mut issue = false;
            let mut selected = true;
            let mut visible = true;
            for (step, f) in std::iter::once(initial)
                .chain(row["frames"].as_array().unwrap())
                .enumerate()
            {
                assert!(visible);
                counts[0] += 1;
                let key: i32 = read(&f["key"]);
                let state: i32 = read(&f["state"]);
                let enabled: bool = read(&f["enabled"]);
                let hit: bool = read(&f["hit"]);
                let message = match key {
                    -2 | -1 if state == 1 => Some([0xd6, -1, 0]),
                    0xd6..=0xdb if state == 1 && enabled && hit => {
                        let was = buttons(menu.draft())[(key - 0xd6) as usize];
                        Some([key, 1 - i32::from(was), 0])
                    }
                    0xdc => Some([key, state, 0]),
                    _ => None,
                };
                assert_eq!(f["message"], json!(message), "case {n} step {step}");
                let mut sounds = vec![];
                if step == 0 {
                    sounds.push("0x58373c");
                }
                match message {
                    Some([_, -1, _]) => visible = false,
                    Some([0xdc, _, _]) => {
                        sounds.push("0x58374c");
                        let (next, ordered) = menu.confirm();
                        actor = next.to_battle();
                        issue = ordered;
                        selected = !ordered;
                        visible = false;
                    }
                    Some([code, _, _]) => {
                        let option = [Attack, Item, Skill, Magic, Aggressive, Automatic]
                            [(code - 0xd6) as usize];
                        sounds.push(if menu.toggle(option) {
                            "0x58374c"
                        } else {
                            "0x583734"
                        });
                    }
                    None if !enabled => sounds.push("0x0"),
                    None => {}
                }
                if visible && f["interrupt"] == true {
                    visible = false;
                    selected = false;
                }
                let order = if issue {
                    [0x10a, 0, role as i32, -1]
                } else {
                    [0x10a, 0, 0, 0]
                };
                assert_eq!(f["operator"], role);
                assert_eq!(
                    f["buttons"],
                    json!(buttons(menu.draft())),
                    "case {n} step {step}"
                );
                assert_eq!(f["flags"], json!(actor), "case {n} step {step}");
                assert_eq!(f["visible"], u8::from(visible));
                assert_eq!(f["sounds"], json!(sounds), "case {n} step {step}");
                assert_eq!(f["selected"], u8::from(selected));
                assert_eq!(f["ready"], u8::from(issue));
                assert_eq!(f["groups"], u8::from(selected));
                assert_eq!(f["command"], json!(order));
                assert_eq!(f["next"], if !visible && selected { 0x4dc7a0 } else { 0 });
            }
            assert!(!visible);
            counts[if issue {
                1
            } else if selected {
                2
            } else {
                3
            }] += 1;
            let meter = if issue {
                [0; 4]
            } else {
                [4096, 2048, 1, i32::from(selected)]
            };
            assert_eq!(row["meter"], json!(meter));
        }
        assert_eq!(counts, [1670, 238, 295, 10]);
    }

    #[test]
    #[ignore = "requires PAL3_TACTICS_TRACE from pal3_tactics_probe.py"]
    fn attack_switch_and_empty_selectors_match_pc() {
        let trace = original();
        let wards = trace["wards"].as_array().unwrap();
        assert_eq!(wards.len(), 6);
        for row in wards {
            for (step, k) in [("initial", "first"), ("final", "second")] {
                let flag: usize = read(&row[k]);
                assert_eq!(row[step], json!([20, 21, 22].map(|i| u8::from(i == flag))));
            }
        }
        let rows = trace["attack"].as_array().unwrap();
        assert_eq!(rows.len(), 166);
        for (n, row) in rows.iter().enumerate() {
            let tactics = Tactics {
                attack: read(&row["allow"]),
                ..Tactics::default()
            };
            let source: i32 = read(&row["source"]);
            let target: i32 = read(&row["target"]);
            let condition: i32 = read(&row["control"]);
            let effects: Vec<usize> = read(&row["effect"]);
            let mut rng = CombatRng::new(read(&row["seed"]));
            // PC probes inject an impossible pair to isolate 0x4d9814.
            // Applying either through 0x4f3e20 always replaces the other.
            let ok = source != target
                && tactics.allows_attack(matches!(condition, 18 | 19))
                && [source, target]
                    .into_iter()
                    .all(|i| row["inactive"] != i && row["absent"] != i)
                && !effects.contains(&23)
                && (!effects.contains(&20)
                    || !effects.contains(&21)
                    || (source >= 5 && rng.next_u15() % 1024 >= 717))
                && read::<f32>(&row["distance"]) <= 13.;
            assert_eq!(row["ok"], ok, "attack {n}");
            assert_eq!(row["draws"], rng.draws(), "attack {n}");
            assert_eq!(row["end"], rng.state(), "attack {n}");
        }
        let mut total = 0;
        for row in trace["choices"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["case"] == "empty" || row["case"] == "direct")
        {
            let tactics = Tactics::from_battle(read(&row["flags"]));
            let mut rng = CombatRng::new(read(&row["seed"]));
            let mut calls = vec![];
            if tactics.support_first && row["direct"] == false {
                calls.push("0x4d8760");
            }
            calls.push("0x4d8af0");
            for _ in [0, 5] {
                calls.extend(["0x4d9d00", "0x4da350", "0x4da900"]);
                if tactics.skill {
                    rng.next_u15();
                }
            }
            calls.push("0x4d9740");
            if tactics.allows_attack(false) {
                calls.extend(["0x4ef980", "0x515b20"]);
                assert_eq!(row["command"], json!([0x103, 0, 0, 5]));
            } else {
                calls.extend(["0x4d9ba0", "0x4da1d0", "0x4da770"]);
                if tactics.skill {
                    rng.next_u15();
                }
                if tactics.item {
                    rng.next_u15();
                }
                assert!(row["command"].is_null());
            }
            let observed: Vec<_> = row["calls"]
                .as_array()
                .unwrap()
                .iter()
                .map(|call| call[0].as_str().unwrap())
                .collect();
            assert_eq!(observed, calls);
            assert_eq!(row["draws"], rng.draws());
            assert_eq!(row["end"], rng.state());
            total += 1;
        }
        assert_eq!(total, 128);
    }
}
