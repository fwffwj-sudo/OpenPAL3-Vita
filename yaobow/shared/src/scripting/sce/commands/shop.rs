use crosscom::ComRc;
use imgui::{Condition, MouseButton, Ui, WindowFlags};
use radiance::{comdef::ISceneManager, input::Key};

use crate::{
    GameType,
    scripting::sce::{SceCommand, SceState},
};

const ROWS_PER_PAGE: usize = 5;

#[derive(Debug, Clone, Default)]
struct ShopCatalog {
    merchant: String,
    stock: Vec<u32>,
}

impl ShopCatalog {
    fn parse(config: &str) -> Self {
        let mut catalog = Self::default();
        for line in config.lines() {
            let line = line.split(';').next().unwrap_or("");
            let Some((key, value)) = line.split_once('$') else { continue };
            let Some((value, _)) = value.split_once('&') else { continue };
            let key = key.trim();
            let value = value.trim();
            if key.eq_ignore_ascii_case("M_Name") && catalog.merchant.is_empty() {
                catalog.merchant = value.to_owned();
            } else if key.eq_ignore_ascii_case("Item_ID")
                && let Ok(id) = value.parse::<u32>()
                && id != 0 && !catalog.stock.contains(&id)
            {
                catalog.stock.push(id);
            }
        }
        catalog
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandOpenShop {
    config_path: String,
    catalog: Option<ShopCatalog>,
    buying: bool,
    selected: usize,
    quantity: i32,
    input_ready: bool,
    feedback: String,
}

impl SceCommandOpenShop {
    pub fn new(config_path: String) -> Self {
        Self {
            config_path,
            catalog: None,
            buying: true,
            selected: 0,
            quantity: 1,
            input_ready: false,
            feedback: String::new(),
        }
    }

    fn select(&mut self, row: usize) {
        if self.selected != row {
            self.selected = row;
            self.quantity = 1;
            self.feedback.clear();
        }
    }

    fn set_buying(&mut self, buying: bool) {
        if self.buying != buying {
            self.buying = buying;
            self.selected = 0;
            self.quantity = 1;
            self.feedback.clear();
        }
    }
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
                let mut catalog = ShopCatalog::parse(&config);
                let data = state.asset_mgr().stats_data();
                catalog.stock.retain(|&id| data.item(id).is_some_and(|item| item.price > 0));
                if !catalog.stock.is_empty() {
                    log::info!("PAL3 shop opened {} ({} items)", self.config_path, catalog.stock.len());
                    self.catalog = Some(catalog);
                    state.global_state_mut().set_adv_input_enabled(false);
                    return;
                }
                log::warn!("PAL3 shop has no priced stock: {}", self.config_path);
            }
            Err(error) => log::warn!("Cannot open PAL3 shop {}: {error:#}", self.config_path),
        }
        state.show_mechanism_notice("无法读取商店商品。".into());
    }

    fn update(&mut self, _: ComRc<ISceneManager>, ui: &Ui, state: &mut SceState, _: f32) -> bool {
        if self.catalog.is_none() {
            return true;
        }

        let ready = self.input_ready;
        let (up, down, fewer, more, switch, mut confirm, mut close) = {
            let input = state.input();
            if !ready {
                self.input_ready = !ui.is_mouse_down(MouseButton::Left)
                    && !ui.is_mouse_released(MouseButton::Left)
                    && [Key::GamePadEast, Key::GamePadSouth, Key::GamePadWest, Key::Escape, Key::Space]
                        .iter().all(|&key| input.get_key_state(key).is_up());
            }
            let pressed = |key| ready && input.get_key_state(key).pressed();
            (
                pressed(Key::GamePadDPadUp),
                pressed(Key::GamePadDPadDown),
                pressed(Key::GamePadDPadLeft),
                pressed(Key::GamePadDPadRight),
                pressed(Key::GamePadWest),
                pressed(Key::GamePadEast) || pressed(Key::Space),
                pressed(Key::GamePadSouth) || pressed(Key::Escape),
            )
        };
        if switch {
            self.set_buying(!self.buying);
        }

        let data = state.asset_mgr().stats_data();
        let persistent = state.global_state().persistent_state();
        let catalog = self.catalog.as_ref().unwrap();
        let entries: Vec<_> = if self.buying {
            catalog.stock.iter().filter_map(|&id| data.item(id).map(|item| (item, item.price))).collect()
        } else {
            persistent.inventory().stacks().iter().filter_map(|stack| {
                let item = data.item(stack.id)?;
                (stack.count > 0 && item.price > 0).then_some((item, (item.price / 2).max(1)))
            }).collect()
        };
        let merchant = catalog.merchant.clone();
        let last = entries.len().saturating_sub(1);
        let row = self.selected.min(last);
        if up {
            self.select(row.saturating_sub(1));
        } else if down {
            self.select((row + 1).min(last));
        } else {
            // Removing the last stack can shorten the sell list. Keep the feedback.
            self.selected = row;
        }

        let current = entries.get(self.selected).map(|(item, price)| (item.id, *price));
        let limit = current.map_or(0, |(id, price)| persistent.shop_quantity_limit(id, price, self.buying));
        self.quantity = (self.quantity + i32::from(more) - i32::from(fewer)).clamp(1, limit.max(1));
        let page = self.selected / ROWS_PER_PAGE;
        let [width, height] = ui.io().display_size;
        let mut new_row = None;
        let mut new_mode = None;
        ui.window("商店##pal3-shop")
            .position([width * 0.10, height * 0.055], Condition::Always)
            .size([width * 0.80, height * 0.89], Condition::Always)
            .flags(WindowFlags::NO_MOVE | WindowFlags::NO_RESIZE | WindowFlags::NO_COLLAPSE)
            .build(|| {
                let _disabled = ui.begin_disabled(!ready);
                if !merchant.is_empty() {
                    ui.text(&merchant);
                    ui.same_line();
                }
                ui.text(format!("金钱 {}", persistent.money()));
                if ui.button("购买") { new_mode = Some(true); }
                ui.same_line();
                if ui.button("出售") { new_mode = Some(false); }
                ui.same_line();
                ui.text(if self.buying { "在售商品" } else { "背包物品（半价出售）" });
                ui.separator();

                let start = page * ROWS_PER_PAGE;
                if entries.is_empty() {
                    ui.text("没有可出售的物品");
                }
                for (index, (item, price)) in entries.iter().enumerate().skip(start).take(ROWS_PER_PAGE) {
                    let owned = persistent.inventory().quantity(item.id);
                    let label = format!("{}    {} 文    持有 {}##{}", item.name, price, owned, item.id);
                    if ui.selectable_config(&label).size([0., 36.]).selected(index == self.selected).build() {
                        new_row = Some(index);
                    }
                }
                {
                    let _unavailable = ui.begin_disabled(page == 0);
                    if ui.button("上一页") { new_row = Some(start - ROWS_PER_PAGE); }
                }
                ui.same_line();
                {
                    let _unavailable = ui.begin_disabled(start + ROWS_PER_PAGE >= entries.len());
                    if ui.button("下一页") { new_row = Some(start + ROWS_PER_PAGE); }
                }
                ui.same_line();
                ui.text(format!("{}/{}", page + 1, entries.len().div_ceil(ROWS_PER_PAGE).max(1)));
                ui.separator();

                {
                    let _unavailable = ui.begin_disabled(self.quantity <= 1);
                    if ui.button_with_size("−##shop-qty", [44., 34.]) { self.quantity -= 1; }
                }
                ui.same_line();
                ui.text(format!("数量 {}", if current.is_some() { self.quantity } else { 0 }));
                ui.same_line();
                {
                    let _unavailable = ui.begin_disabled(self.quantity >= limit);
                    if ui.button_with_size("+##shop-qty", [44., 34.]) { self.quantity += 1; }
                }
                ui.same_line();
                let total = current.map_or(0, |(_, price)| i64::from(price) * i64::from(self.quantity));
                ui.text(format!("合计 {total} 文"));
                ui.same_line();
                {
                    let _unavailable = ui.begin_disabled(limit == 0);
                    confirm |= ui.button_with_size(if self.buying { "确认购买 ○" } else { "确认出售 ○" }, [116., 34.]);
                }
                ui.same_line();
                close |= ui.button_with_size("离开 ×", [91., 34.]);
                if self.feedback.is_empty() && self.buying && limit == 0 && let Some((id, _)) = current {
                    ui.text(if persistent.inventory().quantity(id) >= 99 { "背包已满" } else { "金钱不足" });
                } else {
                    ui.text(&self.feedback);
                }
                ui.text("方向键选商品和数量，□ 切换买卖");
            });
        drop(persistent);

        if close {
            return true;
        }
        if let Some(buying) = new_mode {
            self.set_buying(buying);
        } else if let Some(row) = new_row {
            self.select(row);
        } else if confirm && let Some((id, price)) = current {
            let mut persistent = state.global_state_mut().persistent_state_mut();
            if persistent.trade_shop_item(id, price, self.quantity, self.buying) {
                let action = if self.buying { "已购买" } else { "已出售" };
                let name = data.item(id).map_or("", |item| item.name.as_str());
                self.feedback = format!("{action} {name} ×{}", self.quantity);
                log::info!("PAL3 shop {action}: item={id}, count={}, unit_price={price}", self.quantity);
                self.quantity = 1;
            }
        }
        false
    }
}
