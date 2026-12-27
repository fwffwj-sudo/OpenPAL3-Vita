use super::{SceCommandDlg, SceCommandFadeIn, SceCommandFadeOut, shop::DealConfig};
use crate::{
    openpal3::{loaders::stats::StatsData, states::persistent_state::PersistentState, ui_art::Art},
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::{MouseButton, Ui};
use radiance::{comdef::ISceneManager, input::Key};

#[derive(Debug, Clone)]
pub struct SceCommandShowChatRest {
    config_file: String,
    enough_money_proc: u32,
    not_enough_money_proc: u32,
    after_rest_proc: u32,
    inn: Option<Inn>,
    menu: Menu,
    phase: Phase,
}

#[derive(Debug, Clone)]
struct Inn {
    chat: u32,
    price: i32,
    offer: String,
    welcome: String,
    refused: String,
    goodbye: String,
}

impl Inn {
    // PC 0x44b1b4 checks the quoted room price once, before the welcome.
    fn affordable(&self, saved: &PersistentState) -> bool {
        saved.money() >= self.price
    }

    // 0x44b2d7..0x44b346: only the two outer resource slots of current
    // members are refilled. Payment and plot changes occur under black.
    fn settle(&self, saved: &mut PersistentState, data: &StatsData) {
        for stat in [0, 2] {
            saved.restore_attribute(6, stat, data);
        }
        saved.add_money(-self.price);
        match saved.get_global(i16::MIN) {
            Some(11101) => saved.set_global(i16::MIN, 11200),
            Some(120301) => saved.set_global(i16::MIN, 120302),
            _ => {}
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let config = DealConfig::parse(text);
        let line = |key: &str| config.fields.get(key).map(|s| s.replace("\\n", "\n"));
        let price = line("m_restprice")?.trim().parse::<i32>().ok()?;
        (price >= 0).then_some(Self {
            chat: config.merchant_id.into(),
            price,
            offer: line("m_rest")?,
            welcome: line("m_enough")?,
            refused: line("m_noenough")?,
            goodbye: line("m_restend")?,
        })
    }
}

#[derive(Debug, Clone)]
enum Phase {
    Choose,
    Confirm,
    // Short records have the same text in DealScript but no SCE callbacks.
    Line(SceCommandDlg, bool),
    Night(SceCommandFadeOut),
    Asleep { elapsed_ms: f64 },
    Morning(SceCommandFadeIn),
}

#[derive(Debug, Clone, Default)]
struct Menu {
    ready: bool,
    row: usize,
    held: Option<usize>,
}

impl Menu {
    // Deal/FlagT, FlagM and FlagB form the 87-pixel wide vertical menu.
    fn draw(&mut self, ui: &Ui, art: Option<&Art>, labels: &[&str], price: Option<(i32, i32)>) -> Option<usize> {
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::SMALL)
            .map(|id| ui.push_font(id));
        let [w, h] = ui.io().display_size;
        let scale = (h / 540.).clamp(1., 1.6).max((ui.text_line_height() + 3.) / 24.);
        let width = 87. * scale;
        let x = ((w - width) / 2.).round();
        let y = (h * 0.32).round();
        let step = 24. * scale;
        let [mx, my] = ui.io().mouse_pos;
        let hover = (0..labels.len()).find(|&i| {
            let top = y + step * i as f32;
            mx >= x && mx < x + width && my >= top && my < top + step
        });
        if self.ready && ui.is_mouse_clicked(MouseButton::Left) {
            self.held = hover;
        }
        let clicked = if ui.is_mouse_released(MouseButton::Left) {
            self.held.take().filter(|&i| Some(i) == hover)
        } else {
            None
        };
        let draw = ui.get_foreground_draw_list();
        let tile = |name: &str| art?.atlas(&format!("ui/assistant/deal/flag{name}.tga"));
        let cap = |name: &str, top: f32| {
            if let Some(t) = tile(name) {
                let size = t.size.map(|a| a * scale);
                t.paint(&draw, [x + (width - size[0]) * 0.5, top], size);
            }
        };
        cap("t", y - 32. * scale);
        let bottom = y + step * labels.len() as f32;
        cap("b", bottom);
        let text = |label: &str, cy: f32, color: [f32; 4]| {
            let [tw, th] = ui.calc_text_size(label);
            draw.add_text([((w - tw) / 2.).round(), (cy - th / 2.).round()], color, label);
        };
        let normal = tile("m");
        if self.ready && (ui.io().mouse_delta != [0., 0.] || self.held.is_some())
            && let Some(i) = hover
        {
            self.row = i;
        }
        for (i, &label) in labels.iter().enumerate() {
            let top = y + step * i as f32;
            let min = [x, top];
            let max = [x + width, top + step];
            if let Some(t) = normal {
                t.paint(&draw, min, [width, step]);
            }
            let variant = if self.held == Some(i) && hover == Some(i) { 2 }
                else if i == self.row { 1 } else { 0 };
            let button = art.and_then(|a|
                a.atlas(&format!("subgame/hockshop/control/rawbtn{variant}.tga")));
            if let Some(button) = button {
                button.paint(&draw, min, [width, step]);
            } else {
                draw.add_rect(min, max, [0.74, 1., 0.92, 1.]).filled(true).build();
                if i == self.row {
                    draw.add_rect(min, max, [1., 0.62, 0.08, 1.]).thickness(2.).build();
                }
            }
            let color = if variant == 2 && button.is_some() { [1.; 4] } else { [0.01, 0.08, 0.07, 1.] };
            text(label, top + step / 2., color);
        }
        if let Some((cost, wallet)) = price {
            let label = format!("住宿 {cost} 文    持有 {wallet} 文");
            let half = ui.calc_text_size(&label)[0] / 2. + 12.;
            let cy = bottom + 30. * scale;
            draw.add_rect([w / 2. - half, cy - step / 2.], [w / 2. + half, cy + step / 2.],
                [0.01, 0.09, 0.12, 0.95]).filled(true).build();
            text(&label, cy, [1., 0.92, 0.67, 1.]);
        }
        clicked
    }

    fn poll(&mut self, ui: &Ui, state: &SceState, price: Option<i32>) -> Option<usize> {
        let labels: &[&str] = if price.is_some() { &["确定", "返回"] } else { &["聊天", "住宿", "退出"] };
        let input = state.input();
        let confirm = [Key::GamePadEast, Key::Space, Key::F];
        let back = [Key::GamePadSouth, Key::Escape];
        let pressed = |key| input.get_key_state(key).pressed();
        let ready = self.ready;
        if !ready {
            self.ready = confirm.into_iter().chain(back).all(|k| input.get_key_state(k).is_up())
                && !ui.is_mouse_down(MouseButton::Left) && !ui.is_mouse_down(MouseButton::Right);
        } else if pressed(Key::GamePadDPadDown) || pressed(Key::Down) {
            self.row = (self.row + 1) % labels.len();
        } else if pressed(Key::GamePadDPadUp) || pressed(Key::Up) {
            self.row = (self.row + labels.len() - 1) % labels.len();
        }
        let clicked = self.draw(ui, state.asset_mgr().ui_art().as_deref(), labels,
            price.map(|cost| (cost, state.global_state().persistent_state().money())));
        if !ready {
            None
        } else if back.into_iter().any(pressed) || ui.is_mouse_clicked(MouseButton::Right) {
            Some(labels.len() - 1)
        } else if confirm.into_iter().any(pressed) && !ui.is_mouse_down(MouseButton::Left) {
            Some(self.row)
        } else {
            clicked
        }
    }
}

impl SceCommandShowChatRest {
    pub fn new(config_file: String, enough_money_proc: u32, not_enough_money_proc: u32,
               after_rest_proc: u32) -> Self {
        Self {
            config_file, enough_money_proc, not_enough_money_proc, after_rest_proc,
            inn: None,
            phase: Phase::Choose,
            menu: Menu::default(),
        }
    }

    fn callback(&mut self, state: &mut SceState, id: u32, text: String, sleep: bool) -> bool {
        if id == 0 || !state.context().has_proc(id) || Some(id) == state.context().current_proc_id() {
            self.phase = Phase::Line(SceCommandDlg::new(text), sleep);
            return false;
        }
        if sleep {
            self.phase = Phase::Night(SceCommandFadeOut::new());
            state.context_mut().resume_after_call(Box::new(self.clone()));
        }
        state.call_proc(id);
        true
    }
}

impl SceCommand for SceCommandShowChatRest {
    fn blocks_script(&self) -> bool { true }

    fn initialize(&mut self, _: ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() != crate::GameType::PAL3 || self.inn.is_some() {
            return;
        }
        self.inn = state.asset_mgr().shop_config(&self.config_file).ok().and_then(|s| Inn::parse(&s));
        if let Some(inn) = &self.inn {
            log::info!("PAL3 inn {} menu price={}", self.config_file, inn.price);
            state.global_state_mut().set_adv_input_enabled(false);
        } else {
            log::warn!("Invalid PAL3 inn configuration {}", self.config_file);
            state.show_mechanism_notice("无法读取客栈资料。".into());
        }
    }

    fn update(&mut self, scene: ComRc<ISceneManager>, ui: &Ui, state: &mut SceState, dt: f32) -> bool {
        let Some(inn) = &self.inn else { return true };
        match &mut self.phase {
            Phase::Choose => match self.menu.poll(ui, state, None) {
                None => return false,
                Some(0) => {
                    let chat = inn.chat;
                    if chat != 0 && Some(chat) != state.context().current_proc_id()
                        && ![self.enough_money_proc, self.not_enough_money_proc, self.after_rest_proc].contains(&chat)
                        && state.context().has_proc(chat)
                    {
                        log::info!("PAL3 inn {} conversation {chat}", self.config_file);
                        state.call_proc(chat);
                    } else {
                        state.show_mechanism_notice("掌柜暂时没有话说。".into());
                    }
                    return true;
                }
                Some(1) => {
                    self.menu = Menu::default();
                    self.phase = Phase::Confirm;
                }
                Some(_) => return true,
            },
            Phase::Confirm => {
                state.render_dialog(&inn.offer, dt);
                let Some(action) = self.menu.poll(ui, state, Some(inn.price)) else { return false };
                state.clear_dialog_avatar();
                if action != 0 {
                    self.menu = Menu { row: 1, ..Default::default() };
                    self.phase = Phase::Choose;
                    return false;
                }
                if !inn.affordable(&state.global_state().persistent_state()) {
                    log::info!("PAL3 inn {} refused, charge=0", self.config_file);
                    return self.callback(state, self.not_enough_money_proc, inn.refused.clone(), false);
                }
                return self.callback(state, self.enough_money_proc, inn.welcome.clone(), true);
            }
            Phase::Line(line, sleep) => {
                if line.update(scene, ui, state, dt) {
                    if !*sleep { return true; }
                    self.phase = Phase::Night(SceCommandFadeOut::new());
                }
            }
            Phase::Night(fade) => {
                if fade.update(scene, ui, state, dt) {
                    self.phase = Phase::Asleep { elapsed_ms: 0. };
                }
            }
            Phase::Asleep { elapsed_ms } => {
                // 0x44b2b2 uses unsigned elapsed milliseconds > 1000.
                *elapsed_ms += f64::from(dt.max(0.)) * 1000.;
                if state.fast_forward() || *elapsed_ms >= 1001. {
                    let data = state.asset_mgr().stats_data();
                    inn.settle(&mut state.global_state_mut().persistent_state_mut(), &data);
                    log::info!("PAL3 inn {} rest charge={}", self.config_file, inn.price);
                    self.phase = Phase::Morning(SceCommandFadeIn::new());
                }
            }
            Phase::Morning(fade) => {
                if fade.update(scene, ui, state, dt) {
                    return self.callback(state, self.after_rest_proc, inn.goodbye.clone(), false);
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inn_price_and_dialogue_come_from_the_record() {
        let record = r"Begin,sec1
M_ID $41&
M_RestPrice $73&
M_Rest $掌柜：\n请进&
M_Enough $请&
M_NoEnough $钱不够&
M_RestEnd $再见&
end";
        let inn = Inn::parse(record).unwrap();
        assert_eq!((inn.price, inn.chat), (73, 41));
        assert_eq!(inn.offer, "掌柜：\n请进");
        assert!(Inn::parse(&record.replace("73", "-1")).is_none());
    }

    // Same masks, prices, balances and story inputs as tools/pal3_inn_probe.py.
    #[test]
    #[ignore = "requires PAL3_ASSET_PATH"]
    fn shipped_inn_settlement_matches_pc_party_matrix() {
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let data = assets.stats_data();
        let script = assets.shop_config(r"DealScript\rest\q01rest.txt").unwrap();
        let mut inn = Inn::parse(&script).unwrap();
        assert_eq!(inn.price, 50);
        let mut seed = PersistentState::new("inn-matrix".into());
        for role in 0..5 {
            for (stat, value) in [(0, role), (1, 7 + role), (2, 4 + role)] {
                assert!(seed.stats_mut().set_script_resource(role, stat, value));
            }
            assert!(seed.stats_mut().set_poison(role, role as usize, 3 + role as u8));
        }
        for mask in 1..32 {
            for role in 0..5 {
                seed.party_mut().set_in_team(role, mask & (1 << role) != 0);
            }
            for price in [50, 73] {
                inn.price = price;
                for funds in [price - 1, price, 500] {
                    for (story, next) in [
                        (10600, 10600), (11101, 11200), (120301, 120302), (121200, 121200),
                    ] {
                        let mut saved = seed.clone();
                        saved.add_money(funds);
                        saved.set_global(i16::MIN, story);
                        assert_eq!(inn.affordable(&saved), funds >= price);
                        if inn.affordable(&saved) {
                            inn.settle(&mut saved, &data);
                        }
                        let paid = funds >= price;
                        assert_eq!(saved.money(), if paid { funds - price } else { funds });
                        assert_eq!(saved.get_global(i16::MIN), Some(if paid { next } else { story }));
                        for role in 0..5 {
                            let old = seed.stats().character(role).unwrap();
                            let now = saved.stats().character(role).unwrap();
                            let mut expected = old.current();
                            if paid && mask & (1 << role) != 0 {
                                let max = seed.stats().attributes(role, &data).unwrap();
                                expected.hp = max.hp;
                                expected.mp = max.mp;
                            }
                            assert_eq!(now.current(), expected, "mask={mask} role={role}");
                            assert_eq!(now.poisons(), old.poisons());
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and a single ImGui test thread"]
    fn shipped_inn_flags_and_release_targets() {
        use crate::openpal3::ui_art::fixture;
        let assets = fixture::shipped();
        let art = assets.ui_art().unwrap();
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.io_mut().display_size = [960., 544.];
        if let Some(path) = std::env::var_os("PAL3_UI_PREVIEW_FONT")
            && let Ok(data) = std::fs::read(path)
        {
            ctx.fonts().add_font(&[imgui::FontSource::TtfData {
                data: &data,
                size_pixels: 17.,
                config: Some(imgui::FontConfig {
                    glyph_ranges: imgui::FontGlyphRanges::chinese_full(),
                    ..Default::default()
                }),
            }]);
        }
        let font = ctx.fonts().build_rgba32_texture();
        let font = image::RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
        let mut menu = Menu { ready: true, ..Default::default() };
        let mut frame = |y, down, name, check| {
            ctx.io_mut().mouse_pos = [480., y];
            ctx.io_mut().mouse_down[0] = down;
            let selected = if check {
                menu.draw(ctx.frame(), Some(&art), &["确定", "返回"], Some((50, 100)))
            } else {
                menu.draw(ctx.frame(), Some(&art), &["聊天", "住宿", "退出"], None)
            };
            let draw = ctx.render();
            for piece in ["t", "m", "b"] {
                let tile = art.atlas(&format!("ui/assistant/deal/flag{piece}.tga")).unwrap();
                assert!(draw.draw_lists().flat_map(|l| l.vtx_buffer()).any(
                    |v| v.uv == [tile.uv[0], tile.uv[1]]));
            }
            if let Some(name) = name { fixture::capture(name, draw, &font); }
            selected
        };
        assert_eq!(frame(186., false, Some("inn-menu"), false), None);
        for (i, y) in [186., 210., 234.].into_iter().enumerate() {
            assert_eq!(frame(y, true, None, false), None);
            assert_eq!(frame(y, false, None, false), Some(i));
        }
        assert_eq!(frame(210., true, None, false), None);
        assert_eq!(frame(234., false, None, false), None);
        assert_eq!(frame(186., false, Some("inn-confirm"), true), None);
        assert_eq!(frame(186., true, None, true), None);
        assert_eq!(frame(186., false, None, true), Some(0));
    }
}
