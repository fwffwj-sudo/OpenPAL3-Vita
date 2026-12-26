//! The three combat panels already contain the headers, grid and status strip.
//! Positions below are relative to the alpha-trimmed panel, in original pixels.
use super::super::ui::{aim, native};
use super::*;
use imgui::MouseButton::Left;

const PITCH: f32 = 19.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Choice {
    page: usize,
    pub(super) id: u32,
    pub(super) target: Option<usize>,
}

struct Row<'a> {
    id: u32,
    page: usize,
    name: &'a str,
    description: &'a str,
    amount: i32,
    rank: u8,
    uses: u8,
    mask: [bool; ACTOR_SLOTS],
    group: bool,
    enabled: bool,
    selectable: bool,
}

impl Row<'_> {
    fn choices(&self) -> impl Iterator<Item = Choice> + '_ {
        let single = (0..ACTOR_SLOTS)
            .filter(|&s| !self.group && self.mask[s])
            .map(Some);
        self.group
            .then_some(None)
            .into_iter()
            .chain(single)
            .filter(|_| self.selectable)
            .map(|target| Choice {
                page: self.page,
                id: self.id,
                target,
            })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Tab(usize),
    Scroll(i32),
    Thumb,
    Row(u32),
    Actor(Choice),
}

#[derive(Default)]
pub(super) struct List {
    pub(super) tab: Option<usize>,
    pub(super) offset: usize,
    pub(super) focus: Option<Choice>,
    pressed: Option<(Hit, f32)>,
    highlight: bool,
}

// Use a bounded single line, including at 960 x 544 where the normal game
// font would be taller than a cell. Keep the same face as the rest of PAL3.
struct ListFont {
    size: f32,
    bold: bool,
}

impl ListFont {
    fn text(&self, ui: &Ui, c: Canvas, x: f32, y: f32, width: f32, label: &str, ink: u32) {
        let size = self.size * c.scale;
        let [l, t] = c.pos(x, y);
        let clip = imgui::sys::ImVec4 {
            x: l,
            y: t,
            z: l + width * c.scale,
            w: t + PITCH * c.scale,
        };
        let size = size
            .min(width * c.scale * ui.current_font_size() / ui.calc_text_size(label)[0].max(1.))
            .max(11. * c.scale);
        // Both pointers delimit this live UTF-8 slice; ImGui copies glyph vertices
        // into the current frame, as for the ending cards.
        let paint = |dx: f32, ink| unsafe {
            imgui::sys::ImDrawList_AddText_FontPtr(
                imgui::sys::igGetBackgroundDrawList_Nil(),
                imgui::sys::igGetFont(),
                size,
                imgui::sys::ImVec2 {
                    x: l + dx,
                    y: t + (PITCH * c.scale - size) * 0.5,
                },
                ink,
                label.as_ptr().cast(),
                label.as_ptr().add(label.len()).cast(),
                0.,
                &clip,
            );
        };
        paint(0., ink);
        if self.bold {
            paint(1., ink & 0xbbffffff);
        }
    }
}

fn short_hint(description: &str) -> &str {
    description
        .rsplit('$')
        .map(str::trim)
        .find(|s| !s.is_empty())
        .and_then(|s| s.lines().next())
        .unwrap_or_default()
}

struct Panel<'a> {
    group: &'a str,
    tabs: &'a [&'a str],
    panel: crate::openpal3::ui_art::Tile,
    c: Canvas,
    rows: Vec<Row<'a>>,
    capacity: usize,
    bar_x: f32,
    arrows: [f32; 2],
    bottom: f32,
}

const TOP: f32 = 80.;
fn rank_uses(rank: u8, uses: u8) -> String {
    // Cumulative battle uses saturate at 255. The field is at least two digits.
    format!("{rank}/{uses:02}")
}

impl ActiveTrial {
    pub(super) fn draw_native_list(
        &mut self,
        state: &GlobalState,
        ui: &Ui,
        pad: &TrialInput,
        first: bool,
    ) -> bool {
        self.native_list.draw(
            &mut self.host,
            &state.asset_mgr(),
            state.persistent_state().magic(),
            ui,
            pad,
            first,
        )
    }
}

impl List {
    fn draw(
        &mut self,
        host: &mut BattlePresentationHost,
        assets: &crate::openpal3::asset_manager::AssetManager,
        magic: &crate::openpal3::states::magic::MagicState,
        ui: &Ui,
        pad: &TrialInput,
        first: bool,
    ) -> bool {
        let (source, group, tabs): (_, _, &[&str]) = if let Some(s) = host.trial_item_source() {
            (s, "item", &["recover", "attack", "treasure"])
        } else if let Some((s, skill)) = host.trial_party_action_source() {
            if skill {
                (s, "skill", &["skill"])
            } else {
                (
                    s,
                    "magic",
                    &["water", "fire", "thunder", "wind", "earth", "double"],
                )
            }
        } else {
            return false;
        };
        let Some(panel) = tile(assets, &format!("control/{group}list/{group}panel")) else {
            return false;
        };
        let item = group == "item";
        let skill = group == "skill";
        let data = assets.stats_data();
        let battle = host.commands().battle();
        let rows: Vec<_> = if item {
            battle
                .party_item_rows(&data)
                .into_iter()
                .map(|r| {
                    let def = r.item;
                    let mask = battle.party_item_targets(source, def).unwrap_or_default();
                    let enabled = r.enabled
                        && r.count > 0
                        && mask.contains(&true)
                        && battle.item_bag.usable_item(def.id)
                        && host.has_party_spell_timing(def.id);
                    Row {
                        id: def.id,
                        page: r.page,
                        name: &def.name,
                        description: &def.description,
                        amount: r.remaining.map(i32::from).unwrap_or(r.count),
                        rank: 0,
                        uses: 0,
                        group: matches!(def.use_scope, 2 | 4),
                        mask,
                        enabled,
                        selectable: enabled,
                    }
                })
                .collect()
        } else {
            battle
                .party_spell_rows(&data, magic, source, skill)
                .into_iter()
                .map(|r| {
                    let def = r.spell;
                    let mask = battle.manual_spell_targets(def);
                    let selectable =
                        r.enabled && mask.contains(&true) && host.has_party_spell_timing(def.id);
                    Row {
                        id: def.id,
                        page: r.page,
                        name: &def.name,
                        description: &def.description,
                        amount: if skill { def.qi_cost } else { def.mp_cost },
                        rank: r.rank,
                        uses: r.uses,
                        group: matches!(def.target_mode, 2 | 4),
                        mask,
                        // 0x4f91b0 and 0x4f9390 paint the catalog's resource check.
                        // Targets and effect timing gate selection separately.
                        enabled: r.enabled,
                        selectable,
                    }
                })
                .collect()
        };
        let mut c = native::hud_canvas(ui);
        let left = if item {
            let col = (0..source).filter(|&s| battle.actor(s).is_some()).count();
            6. + native::column(col)
        } else {
            2.
        };
        c.origin = c.pos(left, -panel.size[1] - 17.);
        c.origin[0] = c.origin[0].min(ui.io().display_size[0] - panel.size[0] * c.scale);
        // The skill grid has six rows and no separate scrollbar gutter.
        let capacity = if skill { 6 } else { 5 };
        let bottom = TOP + PITCH * capacity as f32;
        let view = Panel {
            group,
            tabs,
            panel,
            c,
            rows,
            capacity,
            bar_x: if skill { 224. } else { 225. },
            arrows: [if group == "magic" { TOP - 1. } else { TOP }, bottom - 15.],
            bottom,
        };
        let list = self;
        let tab = *list
            .tab
            .get_or_insert_with(|| view.rows.first().map_or(0, |r| r.page));
        let hit = if first || ui.io().want_capture_mouse {
            None
        } else {
            view.hit(ui, host.arena(), list, tab)
        };
        if let Some(focus) = view.input(ui, list, tab, hit, pad, first)
            && let Some(row) = view
                .rows
                .iter()
                .find(|r| r.id == focus.id && r.page == focus.page)
        {
            let result = if item {
                host.use_trial_item(data.item(row.id).unwrap(), focus.target)
            } else {
                let targets = focus
                    .target
                    .map_or(SpellTargets::Group(row.mask), SpellTargets::Single);
                host.use_trial_party_spell(data.magic(row.id).unwrap(), row.rank, targets)
            };
            match result {
                Ok(()) => {
                    list.focus = None;
                    return true;
                }
                Err(e) => log::warn!("PAL3 {group} {} rejected: {e:?}", row.id),
            }
        }
        if (!skill || list.highlight)
            && let Some(slot) = list.focus.and_then(|f| f.target).filter(|&s| s != source)
        {
            host.command_ui()
                .actor_marker(ui, host.commands(), host.arena(), slot);
        }
        view.paint(ui, assets, list, hit);
        true
    }
}

impl Panel<'_> {
    fn tab_pos(&self, i: usize, selected: bool) -> [f32; 2] {
        // Unselected magic tabs lose a transparent pixel at the left.
        let x = 40. + 32. * i as f32;
        match (self.group, selected) {
            ("magic", false) => [x + 1., 29.],
            (_, true) => [x, 29.],
            _ => [x, 30.],
        }
    }

    fn has_thumb(&self, tab: usize) -> bool {
        self.group == "item" || (self.group == "magic" && self.limit(tab) > 0)
    }

    fn visible(&self, tab: usize, offset: usize) -> impl Iterator<Item = &Row<'_>> {
        self.rows
            .iter()
            .filter(move |r| r.page == tab)
            .skip(offset)
            .take(self.capacity)
    }

    fn limit(&self, tab: usize) -> usize {
        self.rows
            .iter()
            .filter(|r| r.page == tab)
            .count()
            .saturating_sub(self.capacity)
    }

    fn inside(&self, ui: &Ui) -> bool {
        self.c
            .hit(ui, 0., 0., self.panel.size[0], self.panel.size[1])
    }

    fn thumb_y(&self, tab: usize, offset: usize) -> f32 {
        let fraction = offset as f32 / self.limit(tab).max(1) as f32;
        TOP + 15. + fraction * (self.bottom - TOP - 58.)
    }

    fn hit(&self, ui: &Ui, arena: &BattleArena, list: &List, tab: usize) -> Option<Hit> {
        let c = self.c;
        let bar_x = self.bar_x;
        let [up, down] = self.arrows;
        let y = (ui.io().mouse_pos[1] - c.origin[1]) / c.scale;
        // Include the two ends of the 26px thumb that extend out of the
        // 16px gutter. A drag starting there must not select the row below.
        if self.has_thumb(tab) && c.hit(ui, bar_x - 5., self.thumb_y(tab, list.offset), 26., 28.) {
            return Some(Hit::Thumb);
        }
        let mut hit = None;
        for i in 0..self.tabs.len() {
            // Item and skill hit boxes retain their original full height.
            let [x, y] = self.tab_pos(i, self.group != "magic" || tab == i);
            let height = if self.group == "magic" && tab != i {
                23.
            } else {
                30.
            };
            if c.hit(ui, x, y, 30., height) {
                hit = Some(Hit::Tab(i));
            }
        }
        if self.group != "skill" && c.hit(ui, bar_x, up, 16., down + 15. - up) {
            hit = if y < up + 15. {
                Some(Hit::Scroll(-1))
            } else if y >= down {
                Some(Hit::Scroll(1))
            } else {
                self.has_thumb(tab).then_some(Hit::Thumb)
            };
        }
        for (i, row) in self.visible(tab, list.offset).enumerate() {
            if self.group == "skill" {
                // The six cells in SkillPanel start just below the printed
                // heading. Keep the last cell clear of the description.
                let edges = [78., 98., 117., 136., 155., 175., 194.];
                if c.hit(ui, 29., edges[i] + 1., 194., edges[i + 1] - edges[i] - 1.) {
                    hit = Some(Hit::Row(row.id));
                }
            } else if c.hit(ui, 30., TOP + i as f32 * PITCH, bar_x - 30., PITCH) {
                hit = Some(Hit::Row(row.id));
            }
        }
        if !self.inside(ui)
            && (self.group != "skill" || list.highlight)
            && let Some(choice) = list.focus
            && let Some(row) = self
                .rows
                .iter()
                .find(|r| r.page == choice.page && r.id == choice.id && r.selectable && !r.group)
            && let Some(slot) = aim::hovered(ui, arena, (0..ACTOR_SLOTS).filter(|&s| row.mask[s]))
        {
            hit = Some(Hit::Actor(Choice {
                target: Some(slot),
                ..choice
            }));
        }
        hit
    }

    fn input(
        &self,
        ui: &Ui,
        list: &mut List,
        tab: usize,
        hit: Option<Hit>,
        pad: &TrialInput,
        first: bool,
    ) -> Option<Choice> {
        let prev = list.focus;
        let old_offset = list.offset;
        let limit = self.limit(tab);
        let inside = self.inside(ui);
        let y = (ui.io().mouse_pos[1] - self.c.origin[1]) / self.c.scale;
        let mut step =
            if !first && inside && !ui.io().want_capture_mouse && ui.io().mouse_wheel != 0. {
                -(ui.io().mouse_wheel.signum() as i32)
            } else {
                0
            };
        let mut click = None;
        if ui.is_mouse_clicked(Left) {
            list.pressed = hit.map(|h| (h, y));
        }
        let drag = matches!(list.pressed, Some((Hit::Thumb, _)));
        if ui.is_mouse_released(Left)
            && let Some((start, from)) = list.pressed.take()
        {
            if matches!(start, Hit::Row(_)) && (from - y).abs() >= PITCH {
                step += (from - y).signum() as i32;
            } else if hit == Some(start) {
                click = Some(start);
            }
        }
        if self.group == "skill" && !first && (pad.page != 0 || step != 0) {
            // One page of six skills. Move one usable row, independent of
            // how many targets the previous skill offered.
            let direction = if pad.page != 0 {
                pad.page
            } else {
                step.signum()
            };
            let rows = self
                .visible(tab, 0)
                .filter(|r| r.selectable)
                .collect::<Vec<_>>();
            let old = prev.and_then(|v| rows.iter().position(|r| r.id == v.id));
            let index = old.map_or(0, |i| {
                (i as i32 + direction).rem_euclid(rows.len() as i32) as usize
            });
            list.focus = rows.get(index).and_then(|row| row.choices().next());
            list.highlight = true;
            list.pressed = None;
            return None;
        }
        let mut next = tab;
        if let Some(Hit::Tab(i)) = click {
            next = i;
            list.offset = 0;
        }
        if let Some(Hit::Scroll(delta)) = click {
            step += delta;
        }
        if drag {
            let frac = ((y - TOP - 28.) / (self.bottom - TOP - 56.)).clamp(0., 1.);
            list.offset = (frac * limit as f32).round() as usize;
        } else {
            list.offset = list.offset.saturating_add_signed(step as isize).min(limit);
        }
        // Up/down traverse pages and then the next populated category.
        // Left/right cycle usable (row, target) pairs on the visible page.
        if !first && pad.page != 0 {
            if pad.page > 0 && list.offset < limit {
                list.offset = (list.offset + self.capacity).min(limit);
            } else if pad.page < 0 && list.offset > 0 {
                list.offset = list.offset.saturating_sub(self.capacity);
            } else {
                for n in 1..self.tabs.len() {
                    let i = (tab as i32 + n as i32 * pad.page).rem_euclid(self.tabs.len() as i32)
                        as usize;
                    if self.rows.iter().any(|r| r.page == i) {
                        next = i;
                        list.offset = 0;
                        break;
                    }
                }
            }
        }
        list.tab = Some(next);
        let changed = first
            || next != tab
            || list.offset != old_offset
            || pad.page != 0
            || step != 0
            || drag
            || matches!(click, Some(Hit::Tab(_)));
        let choices: Vec<_> = self
            .visible(next, list.offset)
            .flat_map(|r| r.choices())
            .collect();
        let old = prev.and_then(|v| choices.iter().position(|&c| c == v));
        list.focus = if changed || choices.is_empty() {
            choices.first().copied()
        } else if self.group == "skill" && old.is_none() && pad.target_step == 0 && !pad.confirm {
            // Leaving a disabled row must not silently arm the first skill.
            None
        } else {
            let index =
                (old.unwrap_or(0) as i32 + pad.target_step).rem_euclid(choices.len() as i32);
            Some(choices[index as usize])
        };
        if !changed
            && pad.target_step == 0
            && (ui.io().mouse_delta != [0., 0.]
                || ui.is_mouse_clicked(Left)
                || click.is_some()
                || (self.group != "item" && prev.is_none()))
        {
            match hit {
                Some(Hit::Row(id)) if list.focus.is_none_or(|f| f.id != id) => {
                    list.focus = choices.iter().find(|v| v.id == id).copied()
                }
                Some(Hit::Actor(v)) if choices.contains(&v) => list.focus = Some(v),
                _ => {}
            }
        }
        if (changed && !drag) || pad.target_step != 0 {
            list.pressed = None;
        }
        if changed || (self.group == "skill" && list.focus.is_none()) {
            list.highlight = false;
        } else if pad.target_step != 0
            || (matches!(hit, Some(Hit::Row(_) | Hit::Actor(_)))
                && (self.group != "skill"
                    || ui.io().mouse_delta != [0., 0.]
                    || ui.is_mouse_clicked(Left)))
        {
            // The wheel button may be directly over row one. A stationary
            // cursor after opening is not a hover change.
            list.highlight = true;
        }
        if self.group == "skill" && !list.highlight && pad.confirm && !changed {
            // Show the current row and its target before accepting a pad order.
            list.highlight = true;
            return None;
        }
        let confirm = old.is_some()
            && prev == list.focus
            && pad.confirm
            && (self.group == "item" || (!ui.is_mouse_down(Left) && !ui.is_mouse_released(Left)));
        list.focus.filter(|&focus| {
            !changed
                && pad.target_step == 0
                && (confirm
                    || click == Some(Hit::Actor(focus))
                    || (focus.target.is_none() && click == Some(Hit::Row(focus.id))))
        })
    }

    fn paint(
        &self,
        ui: &Ui,
        assets: &crate::openpal3::asset_manager::AssetManager,
        list: &List,
        hit: Option<Hit>,
    ) {
        let Some(next) = list.tab else { return };
        let (group, tabs, panel, c, bar_x, bottom) = (
            self.group,
            self.tabs,
            self.panel,
            self.c,
            self.bar_x,
            self.bottom,
        );
        let skill = group == "skill";
        let item = group == "item";
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::SMALL)
            .map(|font| ui.push_font(font));
        c.paint(ui, panel, 0., 0.);
        for (i, key) in tabs.iter().enumerate() {
            let selected = next == i || (group != "magic" && hit == Some(Hit::Tab(i)));
            let frame = usize::from(selected);
            if let Some(icon) = tile(assets, &format!("control/{group}list/{key}{frame}")) {
                let [x, y] = self.tab_pos(i, selected);
                c.paint(ui, icon, x, y);
            }
        }
        if !skill {
            let thumb_y = self.thumb_y(next, list.offset);
            for (base, x, y, hit_id) in [
                // The dark track is baked into the panel. Sprite 3 is solid orange.
                (4, bar_x, self.arrows[0], Some(Hit::Scroll(-1))),
                (7, bar_x, self.arrows[1], Some(Hit::Scroll(1))),
                (0, bar_x - 5., thumb_y, Some(Hit::Thumb)),
            ] {
                if base == 0 && !self.has_thumb(next) {
                    continue;
                }
                let frame = if hit_id.is_some() && hit == hit_id {
                    1 + usize::from(ui.is_mouse_down(Left))
                } else {
                    0
                };
                if let Some(pic) = tile(
                    assets,
                    &format!("control/scrollbar/scrollbar{}", base + frame),
                ) {
                    pic.paint(
                        &ui.get_background_draw_list(),
                        c.pos(x, y),
                        pic.size.map(|v| v * c.scale),
                    );
                }
            }
        }
        // Match a 14px CJK advance on the PC grid. Keep the larger face at
        // handheld resolutions rather than thickening a ten-pixel glyph.
        let bold = !item && c.scale >= 0.9;
        let font = ListFont {
            size: if bold {
                (14. * ui.current_font_size() / ui.calc_text_size("水")[0].max(1.)).clamp(14., 17.)
            } else {
                17.
            },
            bold,
        };
        for (i, row) in self.visible(next, list.offset).enumerate() {
            let y = TOP + PITCH * i as f32;
            let selected = list.focus.is_some_and(|f| f.id == row.id);
            if selected
                && (item || list.highlight)
                && let Some(pic) = tile(assets, "control/itemlist/selpic")
            {
                pic.paint(
                    &ui.get_background_draw_list(),
                    c.pos(31., y),
                    [(bar_x - 31.) * c.scale, PITCH * c.scale],
                );
            }
            let ink = if row.enabled { 0xff060403 } else { 0xff706763 };
            let cost = row.amount.to_string();
            if item {
                font.text(ui, c, 48., y, 130., row.name, ink);
                font.text(ui, c, 197., y, 26., &cost, ink);
            } else {
                let width = |s: &str| ui.calc_text_size(s)[0] * font.size / ui.current_font_size();
                let cost_width = width(&cost).clamp(1., 33.);
                let (name_width, cost_right) = if skill { (128., 219.) } else { (75., 159.) };
                font.text(ui, c, 49., y, name_width, row.name, ink);
                font.text(
                    ui,
                    c,
                    cost_right - cost_width,
                    y,
                    cost_width + 1.,
                    &cost,
                    ink,
                );
                if !skill {
                    let progress = rank_uses(row.rank, row.uses);
                    let progress_width = width(&progress).clamp(1., 55.);
                    font.text(
                        ui,
                        c,
                        196. - progress_width * 0.5,
                        y,
                        progress_width + 1.,
                        &progress,
                        ink,
                    );
                }
            }
            if selected
                || (list.focus.is_none()
                    && (hit == Some(Hit::Row(row.id))
                        || (i == 0 && !matches!(hit, Some(Hit::Row(_))))))
            {
                let hint = short_hint(row.description);
                if !item {
                    let width = if skill { 175. } else { 193. };
                    font.text(ui, c, 48., bottom + 1., width, hint, 0xff364a51);
                } else {
                    font.text(ui, c, 44., bottom + 1., bar_x - 36., hint, 0xff060403);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "native_list_tests.rs"]
mod tests;
