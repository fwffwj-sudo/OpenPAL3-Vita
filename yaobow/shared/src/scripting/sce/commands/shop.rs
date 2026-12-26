mod art;
pub(super) use art::TradeArt;
mod deal;
pub(super) use deal::DealConfig;
mod ledger;
#[cfg(test)]
mod tests;

use self::deal::{
    BargainOutcome, DealCart, DealOfferAfter, DealOfferDialogue, DealOfferResult,
    DealRng,
};
use crate::{
    GameType,
    openpal3::{loaders::stats::StatsData, states::persistent_state::PersistentState},
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::{Condition, MouseButton, Ui, WindowFlags};
use ledger::Mode;
pub(super) use ledger::resale as sale_price;
use radiance::{comdef::ISceneManager, input::Key};
use rand::Rng;

#[derive(Clone, Debug, Default)]
pub struct SceCommandOpenShop {
    config_path: String,
    order: Option<Order>,
}

#[derive(Clone, Debug, Default)]
struct Order {
    config: DealConfig,
    mode: Mode,
    selected: usize,
    sale_group: usize,
    quantity: i32,
    ready: bool,
    feedback: String,
    cart: DealCart,
    reviewing: bool,
    editing: Option<crate::openpal3::pad_focus::PadFocus<(u32, usize)>>,
    offer: Option<i32>,
    tier: i32,
    dialogue: Option<DealOfferDialogue>,
    refusals: i32,
    rng: DealRng,
    fallback: DealRng,
    angry: bool,
    chat: bool,
    intro: Option<DealOfferDialogue>,
}

// Native 0xdc3338 belongs to the active merchant path, not the save slot.
#[derive(Debug)]
struct Visit {
    path: String,
    angry: bool,
    rng: DealRng,
    fallback: DealRng,
}

impl Visit {
    fn resume(&self, path: &str, order: &mut Order) {
        order.rng = self.rng;
        order.fallback = self.fallback;
        order.angry = self.angry && self.path == path;
    }
}

const VISIT: &str = "pal3.deal.visit";

impl SceCommandOpenShop {
    pub fn new(config_path: String) -> Self {
        Self {
            config_path,
            order: None,
        }
    }
}

impl Order {
    fn open(config: DealConfig, data: &StatsData, state: &PersistentState) -> Option<Self> {
        let mode = [Mode::Supplies, Mode::Gear]
            .into_iter()
            .find(|mode| !mode.rows(&config, data, state).is_empty())?;
        let feedback = config
            .dialogue("begintalk")
            .unwrap_or_default()
            .replace("\\n", " ");
        Some(Self {
            config,
            mode,
            quantity: 1,
            feedback,
            ..Default::default()
        })
    }

    fn reset(&mut self) {
        self.refusals = 0;
        self.cart = DealCart::default();
        self.reviewing = false;
        self.editing = None;
        self.offer = None;
        self.dialogue = None;
        self.quantity = 1;
    }

    fn switch(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.reset();
        self.mode = mode;
        self.sale_group = 0;
        self.selected = 0;
        let key = if mode == Mode::Sell {
            "entrysale"
        } else {
            "entrybuy"
        };
        self.feedback = self
            .config
            .dialogue(key)
            .unwrap_or_default()
            .replace("\\n", " ");
    }

    fn stage(&mut self, state: &PersistentState, data: &StatsData, id: u32) -> bool {
        if (self.angry && self.mode != Mode::Sell)
            || !self.mode.rows(&self.config, data, state).contains(&id)
            || !(1..=self.mode.limit(state, id) - self.cart.quantity(id)).contains(&self.quantity)
        {
            return false;
        }
        self.cart.add(id, self.quantity);
        self.quantity = 1;
        self.feedback.clear();
        true
    }

    fn checkout(&mut self, state: &mut PersistentState, data: &StatsData, tier: i32) -> bool {
        if self.angry && self.mode != Mode::Sell {
            return false;
        }
        let Some(total) = self
            .mode
            .settle(&self.cart, &self.config, data, state, tier)
        else {
            self.feedback = if self.mode == Mode::Sell {
                "无法出售，请检查数量和余额。"
            } else {
                self.config
                    .dialogue("noenoughmoney")
                    .unwrap_or("余额或背包容量不足。")
            }
            .replace("\\n", " ");
            return false;
        };
        if self.mode == Mode::Sell {
            self.angry = false;
        }
        let action = if self.mode == Mode::Sell {
            "卖出"
        } else {
            "购入"
        };
        self.feedback = format!(
            "已{action} {} 件，合计 {total} 文",
            self.cart.lines().iter().map(|l| l.1).sum::<i32>()
        );
        log::info!(
            "PAL3 shop {:?} {:?} total={total}",
            self.mode,
            self.cart.lines()
        );
        self.reset();
        // Require release after either a button click or a key press.
        self.ready = false;
        true
    }

    fn bid(&mut self, state: &mut PersistentState, data: &StatsData, tier: i32) {
        let Some(floor) = self.offer else { return };
        if self.angry
            || self.dialogue.is_some()
            || self.mode != Mode::Gear
            || !(floor..5).contains(&tier)
        {
            return;
        }
        let Some(total) = self.cart.total(data) else {
            return;
        };
        let mut random = rand::thread_rng();
        let Some(result) = self.config.roll_equipment_offer(
            total,
            state.money(),
            tier,
            self.refusals,
            &mut self.rng,
            &mut || self.fallback.next15(),
        ) else {
            return;
        };
        if matches!(
            result,
            DealOfferResult::Rolled(BargainOutcome::Refused | BargainOutcome::Forced)
        ) {
            self.refusals += 1;
        }
        if result == DealOfferResult::Rolled(BargainOutcome::Harsh) {
            self.angry = true;
        }
        // 0x461286 forces full price, without the normal provisional gear swap.
        let paid = if result == DealOfferResult::Rolled(BargainOutcome::Forced) {
            let original = self.cart.clone();
            self.cart.clear_assignments();
            let paid = self.checkout(state, data, -1);
            if !paid {
                self.cart = original;
            }
            paid
        } else {
            result == DealOfferResult::Rolled(BargainOutcome::Accepted)
                && self.checkout(state, data, tier)
        };
        self.dialogue =
            self.config
                .equipment_offer_reply(result, tier, random.gen_range(0..2), paid, floor);
        self.ready = false;
    }

    fn advance(&mut self) {
        if let Some(after) = self.dialogue.as_mut().and_then(|d| d.advance()) {
            self.dialogue = None;
            match after {
                DealOfferAfter::Close => self.offer = None,
                DealOfferAfter::Resume(tier) => self.offer = Some(tier),
                DealOfferAfter::CancelCart => self.reset(),
            }
        }
    }

    fn review(
        &mut self,
        ui: &Ui,
        state: &mut PersistentState,
        data: &StatsData,
        keys: Keys,
        art: TradeArt<'_>,
    ) {
        let editing = self.editing.is_some();
        if let Some(focus) = self.editing.as_mut() {
            focus.begin(keys.vertical as i32 + keys.horizontal, keys.confirm);
        }
        let mut edit = |id, action| self.editing.as_mut()
            .is_some_and(|focus| focus.item(ui, (id, action), true));
        ui.text(if editing {
            "方向键选择操作  ○执行  ×返回核对"
        } else if cfg!(vita) {
            "核对清单  L编辑  ○结账"
        } else {
            "核对清单"
        });
        let mut reduce = None;
        let mut remove = None;
        let mut assign = None;
        let mut total = 0i64;
        for &(id, count) in self.cart.lines() {
            let Some(item) = data.item(id) else { continue };
            let value = i64::from(self.mode.price(item).unwrap_or_default()) * i64::from(count);
            total += value;
            ui.text(format!("{} × {count}    {value} 文", item.name));
            ui.same_line();
            if ui.button(format!("减一##{id}")) || edit(id, 0) {
                reduce = Some(id);
            }
            ui.same_line();
            if ui.button(format!("移除##{id}")) || edit(id, 1) {
                remove = Some(id);
            }
            if self.mode == Mode::Gear {
                for role in state
                    .party()
                    .members()
                    .map(|r| r as usize)
                    .filter(|&r| item.usable_by[r])
                {
                    for (slot, category) in [7, 8, 9, 10, 10, 11].into_iter().enumerate() {
                        if category != item.category {
                            continue;
                        }
                        let name = ["景天", "雪见", "龙葵", "紫萱", "长卿"][role];
                        let label = if slot == 3 {
                            "饰一"
                        } else if slot == 4 {
                            "饰二"
                        } else {
                            ""
                        };
                        let staged = self.cart.staged(role, slot) == Some(id);
                        if ui.small_button(format!(
                            "{}{name}{label}##{id}-{slot}",
                            if staged { "已选 " } else { "装备 " }
                        )) || edit(id, 2 + role * 6 + slot) {
                            assign = Some((role, slot, id, staged));
                        }
                        ui.same_line();
                    }
                }
                ui.new_line();
            }
        }
        if let Some(id) = reduce {
            self.cart.remove_one(id);
        } else if let Some(id) = remove {
            self.cart.remove(id);
        } else if let Some((role, slot, id, staged)) = assign {
            if staged {
                self.cart.unstage(role, slot);
            } else if !self.cart.equip(state, data, role, slot, id) {
                self.feedback = "没有可分配的副本，或该位置已有相同装备。".into();
            }
        } else {
            ui.separator();
            ui.text(format!("合计 {total} 文"));
            if ui.button(if editing { "确认结账" } else { "确认结账 ○" })
                || (!editing && keys.confirm && !keys.add_line)
            {
                self.checkout(state, data, -1);
                return;
            }
            if self.mode == Mode::Gear && self.config.dk != 0 {
                ui.same_line();
                if art.button(
                    ui,
                    "还价",
                    "ui/assistant/communal/bdicker",
                    "ui/assistant/communal/undicker",
                    true,
                ) || (!editing && keys.review) {
                    self.editing = None;
                    self.tier = 0;
                    self.dialogue = self.intro.clone();
                    self.offer = Some(0);
                }
            }
            ui.same_line();
            if ui.button("继续选择") {
                self.editing = None;
                self.reviewing = false;
            }
            ui.same_line();
            if ui.button("清空") {
                self.reset();
            }
        }
        if self.cart.lines().is_empty() {
            self.reset();
        }
    }

    fn draw(
        &mut self,
        ui: &Ui,
        state: &mut PersistentState,
        data: &StatsData,
        keys: Keys,
        art: TradeArt<'_>,
    ) -> bool {
        let Keys {
            confirm,
            close,
            switch,
            review,
            add_line,
            maximum,
            vertical,
            horizontal,
        } = keys;
        ui.text(format!(
            "{}    金钱 {} 文",
            self.config.merchant_name,
            state.money()
        ));
        if let Some(dialogue) = &self.dialogue {
            ui.text_wrapped(dialogue.page().unwrap_or("交易结束。"));
            if ui.button("继续") || close || confirm {
                self.advance();
            }
            return false;
        }
        if let Some(floor) = self.offer {
            if close || ui.button("返回清单") {
                self.offer = None;
                return false;
            }
            let total = self.cart.total(data).unwrap_or_default();
            self.tier = (self.tier + vertical as i32).clamp(floor, 4);
            for tier in floor..5 {
                let price = DealConfig::discounted_price(total, tier).unwrap_or_default();
                let discount = tier + 5;
                let clicked = art.button(
                    ui,
                    &format!("{discount} 折"),
                    &format!("ui/assistant/equip/bdk{discount}"),
                    &format!("ui/assistant/equip/undk{discount}"),
                    true,
                );
                ui.same_line();
                let mark = if cfg!(vita) && self.tier == tier { "> " } else { "" };
                ui.text(format!("{mark}{price} 文"));
                if clicked || (confirm && self.tier == tier) {
                    self.bid(state, data, tier);
                    break;
                }
            }
            return false;
        }
        if self.reviewing {
            if close {
                if self.editing.take().is_none() {
                    self.reviewing = false;
                }
            } else {
                if add_line {
                    if self.editing.take().is_none() {
                        self.editing = Some(Default::default());
                    }
                    ui.set_scroll_y(0.);
                }
                self.review(ui, state, data, keys, art);
            }
            return false;
        }
        if close || ui.button("离开 ×") {
            self.reset();
            return true;
        }
        if self.config.merchant_id != 0 {
            ui.same_line();
            if ui.button("聊天") {
                self.reset();
                self.chat = true;
                return true;
            }
        }
        let mut modes = vec![];
        if matches!(self.config.st, 0 | 1 | 3) && !self.config.prop.is_empty() {
            modes.push((Mode::Supplies, "物品"));
        }
        if matches!(self.config.st, 1..=3) && !self.config.equip.is_empty() {
            modes.push((Mode::Gear, "装备"));
        }
        modes.push((Mode::Sell, "出售"));
        for (index, &(mode, label)) in modes.iter().enumerate() {
            ui.same_line();
            if ui.button(label) || (switch && self.mode == mode) {
                self.switch(if switch {
                    modes[(index + 1) % modes.len()].0
                } else {
                    mode
                });
                return false;
            }
        }
        if self.angry && self.mode != Mode::Sell {
            ui.text_wrapped(
                self.config
                    .dialogue("harshtalkbuy")
                    .unwrap_or("掌柜不愿再卖货。")
                    .replace("\\n", " "),
            );
            return false;
        }
        let mut rows = self.mode.rows(&self.config, data, state);
        if self.mode == Mode::Sell {
            for (group, label) in ["全部", "恢复", "宝物", "攻击", "材料", "古董", "装备"]
                .iter()
                .enumerate()
            {
                if group > 0 {
                    ui.same_line();
                }
                if ui.radio_button_bool(*label, self.sale_group == group) {
                    self.sale_group = group;
                    self.selected = 0;
                    self.quantity = 1;
                }
            }
            if self.sale_group != 0 {
                rows.retain(|&id| {
                    data.item(id).and_then(ledger::sale_group) == Some(self.sale_group)
                });
            }
        }
        if rows.is_empty() {
            ui.text("没有可交易的物品");
            if !self.cart.lines().is_empty() && (ui.button("核对清单 △") || review) {
                self.reviewing = true;
            }
            return false;
        }
        let last = rows.len() - 1;
        let selected = self
            .selected
            .min(last)
            .saturating_add_signed(vertical)
            .min(last);
        if self.selected != selected {
            self.quantity = 1;
            self.selected = selected;
        }
        let id = rows[selected];
        let limit = (self.mode.limit(state, id) - self.cart.quantity(id)).max(0);
        self.quantity = (self.quantity + horizontal).clamp(1, limit.max(1));
        let start = selected / 5 * 5;
        ui.text(match self.mode {
            Mode::Gear => "选购装备",
            Mode::Supplies => "选购物品",
            Mode::Sell => "出售背包物品（单件半价取整）",
        });
        let mut pick = None;
        for (i, &row) in rows.iter().enumerate().skip(start).take(5) {
            let item = data.item(row).unwrap();
            let label = format!(
                "{}    {} 文    持有 {}    已选 {}##{row}",
                item.name,
                self.mode.price(item).unwrap(),
                state.inventory().quantity(row),
                self.cart.quantity(row)
            );
            if art.row(ui, &label, i == selected, self.mode == Mode::Sell) {
                pick = Some(i);
            }
        }
        if ui.button("上一页") && start >= 5 {
            pick = Some(start - 5);
        }
        ui.same_line();
        ui.text(format!("{} / {}", start / 5 + 1, rows.len().div_ceil(5)));
        ui.same_line();
        if ui.button("下一页") && start + 5 <= last {
            pick = Some(start + 5);
        }
        if let Some(row) = pick {
            self.selected = row;
            self.quantity = 1;
            return false;
        }
        ui.same_line();
        if art.button(
            ui,
            "−",
            "ui/assistant/communal/sub",
            "ui/assistant/communal/unsub",
            self.quantity > 1,
        ) {
            self.quantity = (self.quantity - 1).max(1);
        }
        ui.same_line();
        let amount = if limit > 0 { self.quantity } else { 0 };
        ui.text(format!("数量 {amount}"));
        ui.same_line();
        if art.button(
            ui,
            "+",
            "ui/assistant/communal/add",
            "ui/assistant/communal/unadd",
            self.quantity < limit,
        ) {
            self.quantity = (self.quantity + 1).min(limit.max(1));
        }
        ui.same_line();
        if ui.button(if cfg!(vita) { "最大 R" } else { "最大" }) || maximum {
            self.quantity = limit.max(1);
        }
        ui.same_line();
        let unit = self.mode.price(data.item(id).unwrap()).unwrap();
        ui.text(format!(
            "合计 {} 文",
            i64::from(unit) * i64::from(self.quantity.min(limit))
        ));
        let (add, buy) = {
            let _disabled = ui.begin_disabled(limit <= 0);
            let add = ui.button(if cfg!(vita) { "加入清单 L" } else { "加入清单" }) || add_line;
            ui.same_line();
            let buy = ui.button(if self.mode == Mode::Sell {
                "核对出售 ○"
            } else {
                "核对选购 ○"
            });
            (add, buy)
        };
        ui.same_line();
        if (ui.button("核对清单 △") || review) && !self.cart.lines().is_empty() {
            self.reviewing = true;
        } else if (buy || confirm || add) && self.stage(state, data, id) {
            if !add {
                self.reviewing = true;
            }
        }
        false
    }
}

#[derive(Default)]
struct Keys {
    confirm: bool,
    close: bool,
    switch: bool,
    review: bool,
    add_line: bool,
    maximum: bool,
    vertical: isize,
    horizontal: i32,
}

impl SceCommand for SceCommandOpenShop {
    fn blocks_script(&self) -> bool {
        true
    }

    fn initialize(&mut self, _: ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() != GameType::PAL3 {
            return;
        }
        match state.asset_mgr().shop_config(&self.config_path) {
            Ok(config) => {
                self.order = Order::open(
                    DealConfig::parse(&config),
                    &state.asset_mgr().stats_data(),
                    &state.global_state().persistent_state(),
                );
            }
            Err(error) => log::warn!("Cannot open PAL3 shop {}: {error:#}", self.config_path),
        }
        if let Some(order) = &mut self.order {
            if let Some(visit) = state
                .ext_mut()
                .get(VISIT)
                .and_then(|v| v.downcast_ref::<Visit>())
            {
                visit.resume(&self.config_path, order);
            } else {
                order.rng = DealRng::seeded(rand::random());
                order.fallback = DealRng::seeded(rand::random());
            }
            if order.config.dk != 0 {
                order.intro = DealOfferDialogue::intro(state.asset_mgr().vfs()).ok();
            }
            state.global_state_mut().set_adv_input_enabled(false);
        } else {
            state.show_mechanism_notice("无法读取商店商品。".into());
        }
    }

    fn update(&mut self, _: ComRc<ISceneManager>, ui: &Ui, state: &mut SceState, _: f32) -> bool {
        let Some(order) = self.order.as_mut() else {
            return true;
        };
        let ready = order.ready;
        let keys = {
            let input = state.input();
            if !ready {
                order.ready = !ui.is_mouse_down(MouseButton::Left)
                    && !ui.is_mouse_released(MouseButton::Left)
                    && [
                        Key::GamePadEast,
                        Key::GamePadSouth,
                        Key::GamePadWest,
                        Key::GamePadNorth,
                        Key::GamePadL,
                        Key::GamePadR,
                        Key::Escape,
                        Key::Space,
                    ]
                    .iter()
                    .all(|&key| input.get_key_state(key).is_up());
            }
            let pressed = |key| ready && input.get_key_state(key).pressed();
            Keys {
                confirm: pressed(Key::GamePadEast) || pressed(Key::Space),
                close: pressed(Key::GamePadSouth) || pressed(Key::Escape),
                switch: pressed(Key::GamePadWest),
                review: pressed(Key::GamePadNorth),
                add_line: pressed(Key::GamePadL),
                maximum: pressed(Key::GamePadR),
                vertical: isize::from(pressed(Key::GamePadDPadDown) || pressed(Key::Down))
                    - isize::from(pressed(Key::GamePadDPadUp) || pressed(Key::Up)),
                horizontal: i32::from(pressed(Key::GamePadDPadRight) || pressed(Key::Right))
                    - i32::from(pressed(Key::GamePadDPadLeft) || pressed(Key::Left)),
            }
        };
        let data = state.asset_mgr().stats_data();
        let art = state.asset_mgr().ui_art();
        let mut persistent = state.global_state_mut().persistent_state_mut();
        let [w, h] = ui.io().display_size;
        let done = ui
            .window("商店##pal3-shop")
            .position([w * 0.08, h * 0.04], Condition::Always)
            .size([w * 0.84, h * 0.92], Condition::Always)
            .flags(WindowFlags::NO_MOVE | WindowFlags::NO_RESIZE | WindowFlags::NO_COLLAPSE)
            .build(|| {
                let _disabled = ui.begin_disabled(!ready);
                let close = order.draw(ui, &mut persistent, &data, keys, TradeArt(art.as_deref()));
                ui.text_wrapped(&order.feedback);
                close
            })
            .unwrap_or(false);
        drop(persistent);
        if done {
            state.ext_mut().insert(
                VISIT.into(),
                Box::new(Visit {
                    path: self.config_path.clone(),
                    angry: order.angry,
                    rng: order.rng,
                    fallback: order.fallback,
                }),
            );
            let proc = u32::from(order.config.merchant_id);
            if order.chat && proc != 0 && state.context().has_proc(proc) {
                state.call_proc(proc);
            }
            self.order = None;
        }
        done
    }
}
