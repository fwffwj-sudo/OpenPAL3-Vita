use super::pawnshop::{BUY, INVEST, MANAGEMENT, PawnshopLevels, PawnshopState, SALE};
use super::shop::TradeArt;
use crate::{
    GameType,
    openpal3::{loaders::stats::StatsData, states::persistent_state::PersistentState},
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::{Condition, MouseButton, Ui, WindowFlags};
use radiance::{comdef::ISceneManager, input::Key};
use std::rc::Rc;

#[derive(Clone)]
pub struct SceCommandOpenPawnshop {
    help_proc: i32,
    screen: Option<Screen>,
}

impl std::fmt::Debug for SceCommandOpenPawnshop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SceCommandOpenPawnshop")
            .field(&self.help_proc)
            .finish()
    }
}

impl SceCommandOpenPawnshop {
    pub fn new(help_proc: i32) -> Self {
        Self {
            help_proc,
            screen: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Main,
    Invest,
    Buy,
    Sell,
    Policy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exit {
    Stay,
    Close,
    Chat,
}

#[derive(Default)]
struct PawnKeys {
    cancel: bool,
    confirm: bool,
    vertical: i32,
    horizontal: i32,
    large: i32,
    maximum: bool,
}

#[derive(Clone)]
struct Screen {
    focus: crate::openpal3::pad_focus::PadFocus<usize>,
    levels: Rc<PawnshopLevels>,
    page: Page,
    amount: i32,
    notice: String,
    offers: Vec<(u32, i32)>,
    selected: Vec<u32>,
    sales: Vec<(u32, i32)>,
    ready: bool,
}

impl Screen {
    fn open(levels: Rc<PawnshopLevels>, state: &mut PersistentState) -> Self {
        let notice = levels
            .claim_payout(state)
            .map(|n| format!("本次分红 {n} 文，已入账。"))
            .unwrap_or_default();
        Self {
            focus: Default::default(),
            levels,
            notice,
            page: if state.pawnshop.principal == 0 {
                Page::Invest
            } else {
                Page::Main
            },
            amount: 0,
            offers: vec![],
            selected: vec![],
            sales: vec![],
            ready: false,
        }
    }

    fn back(&mut self, shop: &PawnshopState) -> Exit {
        if self.page == Page::Main || (self.page == Page::Invest && shop.principal == 0) {
            return Exit::Close;
        }
        self.page = Page::Main;
        self.focus = Default::default();
        self.selected.clear();
        self.sales.clear();
        self.offers.clear();
        self.amount = 0;
        self.ready = false;
        Exit::Stay
    }

    fn transact(&mut self, state: &mut PersistentState, data: &StatsData) {
        let result = match self.page {
            Page::Buy => self
                .levels
                .buy(state, data, &self.selected)
                .map(|n| format!("收购完成，支出 {n} 文。")),
            Page::Sell => self
                .levels
                .sell(state, data, &self.sales)
                .map(|n| format!("典当完成，收入 {n} 文。")),
            Page::Invest => self
                .levels
                .invest(state, self.amount)
                .then(|| format!("已投资 {} 文。", self.amount)),
            _ => return,
        };
        if let Some(message) = result {
            self.notice = message;
            self.back(&state.pawnshop);
        } else {
            self.notice = "未成交，请核对金额、选择和背包余量。".into();
        }
    }

    fn settings(&mut self, ui: &Ui, shop: &mut PawnshopState) {
        for (group, (title, choices, active)) in [
            (
                "经营方针",
                &["灵丹妙药", "南北杂货", "奇珍异宝", "来者不拒"][..],
                (shop.policy + 3) % 4,
            ),
            ("当期", &["长", "中", "短"][..], shop.term),
            ("利率", &["高", "中", "低"][..], shop.interest),
            ("拆当率", &["高", "中", "低"][..], shop.forfeiture),
        ]
        .into_iter()
        .enumerate()
        {
            ui.text(title);
            for (choice, label) in choices.iter().enumerate() {
                ui.same_line();
                if ui.radio_button_bool(format!("{label}##{group}"), active == choice)
                    || self.focus.item(ui, group * 4 + choice, true)
                {
                    self.levels.select(shop, group, choice);
                }
            }
        }
        ui.text("再次点选可恢复该项默认设置。");
    }

    fn draw(
        &mut self,
        ui: &Ui,
        state: &mut PersistentState,
        data: &StatsData,
        keys: PawnKeys,
        art: TradeArt<'_>,
    ) -> Exit {
        let shop = &state.pawnshop;
        let flags = self.levels.flags(shop);
        ui.text(format!(
            "{} 级    本金 {} 文    现银 {} 文",
            ["E", "D", "C", "B", "A"][shop.grade()],
            shop.principal,
            state.money()
        ));
        if !self.notice.is_empty() {
            ui.text_wrapped(&self.notice);
        }
        ui.separator();
        if keys.cancel
            || art.pawn(
                ui,
                if self.page == Page::Main {
                    "退出"
                } else {
                    "返回"
                },
                true,
            )
        {
            return self.back(shop);
        }
        let step = if keys.vertical != 0 || self.page == Page::Sell {
            keys.vertical
        } else {
            keys.horizontal
        };
        self.focus.begin(step, keys.confirm);
        match self.page {
            Page::Main => {
                for (mask, page, label) in [
                    (SALE, Page::Sell, "典当"),
                    (BUY, Page::Buy, "收购"),
                    (MANAGEMENT, Page::Policy, "经营"),
                    (INVEST, Page::Invest, "增资"),
                ] {
                    ui.same_line();
                    let enabled = flags & mask != 0;
                    if art.pawn(ui, label, enabled) || self.focus.item(ui, mask as usize, enabled) {
                        self.page = page;
                        self.focus = Default::default();
                        self.notice.clear();
                        if page == Page::Buy {
                            self.offers = self.levels.offers(state, data);
                        }
                        return Exit::Stay;
                    }
                }
                ui.same_line();
                if art.pawn(ui, "聊天", true) || self.focus.item(ui, 0, true) {
                    return Exit::Chat;
                }
                ui.text("投资累计达到 125000、250000、375000、500000 文时升级。");
                ui.text("D 级起可收购并领取分红，C 级起可调整经营方针。");
            }
            Page::Invest => {
                let limit = self.levels.investment_max(state);
                if limit == 0 {
                    ui.text("目前没有可投入的现银。");
                    return Exit::Stay;
                }
                let delta = keys.horizontal - keys.vertical * 1000 + keys.large * 25000;
                self.amount = self.amount.saturating_add(delta).clamp(0, limit);
                art.investment(ui, limit, &mut self.amount);
                ui.input_int("精确金额", &mut self.amount).build();
                self.amount = self.amount.clamp(0, limit);
                if art.pawn(ui, "全部投入", true) || keys.maximum {
                    self.amount = limit;
                }
                ui.same_line();
                if art.pawn(ui, "确认投资", self.amount > 0)
                    || (keys.confirm && self.amount > 0 && delta == 0 && !keys.maximum)
                {
                    self.transact(state, data);
                }
            }
            Page::Policy => self.settings(ui, &mut state.pawnshop),
            Page::Buy => {
                if self.offers.is_empty() {
                    ui.text("暂无可收购的物品。");
                    return Exit::Stay;
                }
                let mut total = 0i64;
                for &(id, price) in &self.offers {
                    let Some(item) = data.item(id) else { continue };
                    let mut chosen = self.selected.contains(&id);
                    let label = format!(
                        "{}    {price} 文    持有 {}##{id}",
                        item.name,
                        state.inventory().quantity(id)
                    );
                    let changed = if art.0.is_some() {
                        let clicked = art.row(ui, &label, chosen, false);
                        chosen ^= clicked;
                        clicked
                    } else {
                        ui.checkbox(&label, &mut chosen)
                    };
                    let toggle = self.focus.item(ui, id as usize, true);
                    if toggle && !changed {
                        chosen = !chosen;
                    }
                    if changed || toggle {
                        if chosen {
                            self.selected.push(id);
                        } else {
                            self.selected.retain(|&i| i != id);
                        }
                    }
                    if chosen {
                        total += i64::from(price);
                    }
                }
                ui.text(format!("合计 {total} 文"));
                if art.pawn(ui, "确认收购", !self.selected.is_empty())
                    || self.focus.item(ui, usize::MAX, !self.selected.is_empty())
                {
                    self.transact(state, data);
                }
            }
            Page::Sell => {
                let mut total = 0i64;
                for stack in state.inventory().stacks() {
                    let id = stack.id;
                    let Some(item) = data.item(id) else { continue };
                    let Some(price) = self.levels.sale_price(shop, item) else {
                        continue;
                    };
                    if stack.count <= 0 {
                        continue;
                    }
                    let mut count = self.sales.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
                    let old = count;
                    if self.focus.focused(id as usize) {
                        count = if keys.maximum {
                            stack.count.min(99)
                        } else {
                            (count + keys.horizontal).clamp(0, stack.count.min(99))
                        };
                    }
                    let changed = ui.slider(
                        format!("{}    {price} 文##{id}", item.name),
                        0,
                        stack.count.min(99),
                        &mut count,
                    );
                    if self.focus.item(ui, id as usize, true) && !changed && count == old {
                        count = if count == 0 { 1 } else { 0 };
                    }
                    if count != old {
                        self.sales.retain(|s| s.0 != id);
                        if count > 0 {
                            self.sales.push((id, count));
                        }
                    }
                    total += i64::from(count) * i64::from(price);
                }
                ui.text(format!("合计 {total} 文"));
                if art.pawn(ui, "确认典当", !self.sales.is_empty())
                    || self.focus.item(ui, usize::MAX, !self.sales.is_empty())
                {
                    self.transact(state, data);
                }
            }
        }
        Exit::Stay
    }
}

fn callback(exit: Exit, operand: i32) -> Option<u32> {
    (exit == Exit::Chat && operand > 0).then_some(operand as u32)
}

impl SceCommand for SceCommandOpenPawnshop {
    fn blocks_script(&self) -> bool {
        true
    }

    fn initialize(&mut self, _: ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() != GameType::PAL3 {
            return;
        }
        if !state.global_state().persistent_state().pawnshop.valid() {
            state.show_mechanism_notice("新安当经营记录异常。".into());
            return;
        }
        match PawnshopLevels::load(state.asset_mgr().vfs()) {
            Ok(levels) => {
                state.global_state_mut().set_adv_input_enabled(false);
                self.screen = Some(Screen::open(
                    Rc::new(levels),
                    &mut state.global_state_mut().persistent_state_mut(),
                ));
            }
            Err(error) => {
                log::warn!("PAL3 HockShop: {error:#}");
                state.show_mechanism_notice("无法读取新安当经营配置。".into());
            }
        }
    }

    fn update(&mut self, _: ComRc<ISceneManager>, ui: &Ui, state: &mut SceState, _: f32) -> bool {
        let Some(screen) = self.screen.as_mut() else {
            return true;
        };
        let ready = screen.ready;
        let keys = {
            let input = state.input();
            let keys = [
                Key::Escape, Key::GamePadSouth, Key::GamePadEast, Key::GamePadNorth,
                Key::GamePadDPadLeft, Key::GamePadDPadRight, Key::GamePadDPadUp,
                Key::GamePadDPadDown, Key::GamePadL, Key::GamePadR,
            ];
            if !ready {
                screen.ready = !ui.is_mouse_down(MouseButton::Left)
                    && !ui.is_mouse_released(MouseButton::Left)
                    && keys.iter().all(|&k| input.get_key_state(k).is_up());
            }
            let pressed = |k| ready && input.get_key_state(k).pressed();
            let axis = |minus, plus| i32::from(pressed(plus)) - i32::from(pressed(minus));
            PawnKeys {
                cancel: pressed(Key::Escape) || pressed(Key::GamePadSouth),
                confirm: pressed(Key::GamePadEast),
                maximum: pressed(Key::GamePadNorth),
                vertical: axis(Key::GamePadDPadUp, Key::GamePadDPadDown),
                horizontal: axis(Key::GamePadDPadLeft, Key::GamePadDPadRight),
                large: axis(Key::GamePadL, Key::GamePadR),
            }
        };
        let art = state.asset_mgr().ui_art();
        let data = state.asset_mgr().stats_data();
        let [w, h] = ui.io().display_size;
        let exit = ui
            .window("新安当##pal3-pawnshop")
            .position([w * 0.08, h * 0.04], Condition::Always)
            .size([w * 0.84, h * 0.92], Condition::Always)
            .flags(WindowFlags::NO_MOVE | WindowFlags::NO_RESIZE | WindowFlags::NO_COLLAPSE)
            .build(|| {
                let _disabled = ui.begin_disabled(!ready);
                screen.draw(
                    ui,
                    &mut state.global_state_mut().persistent_state_mut(),
                    &data,
                    keys,
                    TradeArt(art.as_deref()),
                )
            })
            .unwrap_or(Exit::Stay);
        if exit == Exit::Stay {
            return false;
        }
        self.screen = None;
        // UI 7 event A01B05 closes the screen before scheduling the help procedure.
        if let Some(proc) = callback(exit, self.help_proc).filter(|&p| state.context().has_proc(p))
        {
            state.call_proc(proc);
        }
        true
    }
}

#[test]
fn pawnshop_help_is_only_dispatched_by_chat() {
    assert_eq!(callback(Exit::Stay, 1297), None);
    assert_eq!(callback(Exit::Close, 1297), None);
    assert_eq!(callback(Exit::Chat, 0), None);
    assert_eq!(callback(Exit::Chat, -1), None);
    assert_eq!(callback(Exit::Chat, 1297), Some(1297));
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a single ImGui test thread"]
fn shipped_pawnshop_entry_payments_merchant_and_story_markers() {
    use crate::openpal3::{asset_manager::AssetManager, scene::alpha_test_factory};
    let assets = AssetManager::new(
        alpha_test_factory(),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    );
    crate::openpal3::ui_art::fixture::install(&assets);
    let art = assets.ui_art().unwrap();
    let data = assets.stats_data();
    let sce = assets.load_sce("Q01");
    assert_eq!(
        &sce.procs[&1326].inst,
        [103, 0, 0, 0, 17, 5, 0, 0].as_slice()
    );
    assert_eq!(sce.procs[&1297].inst.len(), 1574);
    assert_eq!(&sce.procs[&1297].inst[..2], 101u16.to_le_bytes().as_slice());
    for (scene, proc, offset) in [
        ("M24", 1005, 3278),
        ("M24", 1006, 3324),
        ("Q08", 123, 13090),
        ("Q11", 1001, 3490),
        ("Q16", 1001, 2482),
    ] {
        let scene = assets.load_sce(scene);
        let code = &scene.procs[&proc].inst[offset..];
        assert_eq!(&code[..2], &13u16.to_le_bytes());
        assert_eq!(&code[4..8], &1i32.to_le_bytes());
        assert_eq!(&code[8..10], &(-32719i16).to_le_bytes());
    }
    let levels = Rc::new(PawnshopLevels::load(assets.vfs()).unwrap());
    let mut state = PersistentState::new("OpenPAL3".into());
    state.add_money(300000);
    let mut screen = Screen::open(levels.clone(), &mut state);
    assert_eq!(screen.page, Page::Invest);
    screen.amount = 125000;
    assert_eq!(screen.back(&state.pawnshop), Exit::Close);
    assert_eq!((state.money(), state.pawnshop.principal), (300000, 0));
    let mut screen = Screen::open(levels.clone(), &mut state);
    screen.amount = 125000;
    screen.transact(&mut state, &data);
    screen.transact(&mut state, &data);
    assert_eq!(
        (screen.page, state.money(), state.pawnshop.grade()),
        (Page::Main, 175000, 1)
    );
    state.set_global(-32719, 1);
    let mut screen = Screen::open(levels.clone(), &mut state);
    assert_eq!((state.money(), state.get_global(-32719)), (200000, Some(0)));
    screen.page = Page::Invest;
    screen.amount = 125000;
    screen.transact(&mut state, &data);
    assert!(levels.select(&mut state.pawnshop, 0, 1));
    assert!(levels.select(&mut state.pawnshop, 2, 0));
    assert_eq!(
        (
            state.money(),
            state.pawnshop.grade(),
            state.pawnshop.policy,
            state.pawnshop.interest
        ),
        (75000, 2, 2, 0)
    );
    let mut imgui = imgui::Context::create();
    imgui.set_ini_filename(None);
    imgui.io_mut().display_size = [960., 544.];
    imgui.fonts().build_rgba32_texture();
    state.inventory_mut().add_stack(6201, 2);
    for page in [
        Page::Main,
        Page::Invest,
        Page::Policy,
        Page::Buy,
        Page::Sell,
    ] {
        screen.page = page;
        if page == Page::Buy {
            screen.offers = levels.offers(&mut state, &data);
        }
        let ui = imgui.frame();
        let exit = ui
            .window("pawnshop-test")
            .size([800., 480.], Condition::Always)
            .build(|| screen.draw(ui, &mut state, &data, PawnKeys::default(), TradeArt(Some(&art))))
            .unwrap();
        assert_eq!(exit, Exit::Stay);
        assert!(imgui.render().total_vtx_count > 0);
    }
    let mut frame = |screen: &mut Screen, state: &mut PersistentState, keys| {
        let ui = imgui.frame();
        let exit = ui.window("pawnshop-test")
            .size([800., 480.], Condition::Always)
            .build(|| screen.draw(ui, state, &data, keys, TradeArt(Some(&art))))
            .unwrap();
        imgui.render();
        exit
    };
    let confirm = || PawnKeys { confirm: true, ..Default::default() };
    let next = || PawnKeys { vertical: 1, ..Default::default() };
    screen.back(&state.pawnshop);
    frame(&mut screen, &mut state, PawnKeys::default());
    frame(&mut screen, &mut state, confirm());
    assert_eq!(screen.page, Page::Sell);
    frame(&mut screen, &mut state, PawnKeys::default());
    frame(&mut screen, &mut state, PawnKeys { maximum: true, ..Default::default() });
    assert_eq!(screen.sales, [(6201, 2)]);
    frame(&mut screen, &mut state, next());
    frame(&mut screen, &mut state, confirm());
    assert_eq!(screen.page, Page::Main);
    frame(&mut screen, &mut state, PawnKeys::default());
    for _ in 0..3 {
        frame(&mut screen, &mut state, next());
    }
    frame(&mut screen, &mut state, confirm());
    assert_eq!(screen.page, Page::Invest);
    frame(&mut screen, &mut state, PawnKeys { large: 1, ..Default::default() });
    assert_eq!(screen.amount, 25000);
    frame(&mut screen, &mut state, PawnKeys { cancel: true, ..confirm() });
    assert_eq!(screen.page, Page::Main);
    assert_eq!(
        (state.money(), state.inventory().quantity(6201)),
        (75050, 0)
    );
    state.set_scene_name("Q01".into(), "1n01b".into());
    let dir = std::env::temp_dir().join(format!(
        "pal3-pawn-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir(&dir).unwrap();
    let slot = dir.join("0.json");
    state.save_to_path(&slot).unwrap();
    let mut restored = PersistentState::load_from_path("OpenPAL3", &slot).unwrap();
    std::fs::remove_file(slot).unwrap();
    std::fs::remove_dir(dir).unwrap();
    let mut screen = Screen::open(levels, &mut restored);
    assert_eq!(screen.page, Page::Main);
    assert_eq!(
        (
            restored.money(),
            restored.pawnshop.grade(),
            restored.pawnshop.policy,
            restored.pawnshop.interest
        ),
        (75050, 2, 2, 0)
    );
    for (steps, page) in [(1, Page::Buy), (2, Page::Policy), (4, Page::Main)] {
        frame(&mut screen, &mut restored, PawnKeys::default());
        for _ in 0..steps {
            frame(&mut screen, &mut restored, next());
        }
        let exit = frame(&mut screen, &mut restored, confirm());
        assert_eq!(screen.page, page);
        if page == Page::Main {
            assert_eq!(exit, Exit::Chat);
            break;
        }
        assert_eq!(exit, Exit::Stay);
        frame(&mut screen, &mut restored, PawnKeys::default());
        frame(&mut screen, &mut restored, confirm());
        if page == Page::Policy {
            assert_eq!(restored.pawnshop.policy, 1);
        } else if let Some(&(id, _)) = screen.offers.first() {
            assert_eq!(screen.selected, [id]);
        }
        frame(&mut screen, &mut restored, PawnKeys { cancel: true, ..confirm() });
        assert_eq!(restored.money(), 75050);
    }
}
