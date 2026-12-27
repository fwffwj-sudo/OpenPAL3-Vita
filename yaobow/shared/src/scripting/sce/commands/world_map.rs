//! SCE 102(13) opens travel. The game's own BigMap.sce owns each
//! transition, including the two Shushan branches and their layer changes.
use super::super::{SceCommand, SceState};
use crate::openpal3::{
    asset_manager::AssetManager,
    loaders::sce_loader::{SceFile, sce_load_from_file},
    ui_art::Art,
};
use common::store_ext::StoreExt2;
use crosscom::ComRc;
use imgui::{MouseButton, Ui};
use mini_fs::StoreExt;
use radiance::{comdef::ISceneManager, input::Key};
use radiance_scripting::{comdef::services::ISprite, services::sprite::SpriteUploader};
use std::{fmt, rc::Rc};

const SCRIPT: &str = "/basedata/basedata/ui/BigMap/BigMap.sce";

// Only the outdoor landing areas of unlocked towns support manual flight.
// Other areas (notably dungeons) must use their script-controlled exit.
pub(crate) fn city_flight(map: &str, block: &str, mask: u64) -> bool {
    if mask == 0 {
        return false;
    }
    let id = [
        ("q01", "x", 36), ("q02", "q02", 2), ("q03", "q03", 37),
        ("q04", "q04", 22), ("q05", "q05", 31), ("q06", "q06", 9),
        ("q07", "q07", 0), ("q08", "q08", 28), ("q08", "q08p", 28),
        ("q09", "c", 19), ("q11", "q11", 20), ("q12", "q12", 11),
        ("q13", "q13", 10), ("q15", "q15", 35), ("q16", "q16", 1),
    ].into_iter().find(|(m, b, _)| map.eq_ignore_ascii_case(m) && block.eq_ignore_ascii_case(b));
    id.is_some_and(|(_, _, index)| mask & (1u64 << index) != 0)
}

fn destinations(script: &SceFile, mask: u64) -> Vec<u32> {
    (100..138).filter(|&id| {
        // The two ship entries only contain ScriptRunMode pairs.
        !matches!(id, 106 | 107)
            && mask & (1u64 << (id - 100)) != 0
            && script.procs.contains_key(&id)
            && script.proc_headers.iter().any(|p| p.id == id)
    }).collect()
}

#[derive(Clone)]
pub(crate) struct SceCommandSwitchRs {
    mode: i32,
    menu: Option<Box<Menu>>,
}

impl fmt::Debug for SceCommandSwitchRs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SceCommandSwitchRs").field("mode", &self.mode).finish()
    }
}

impl SceCommandSwitchRs {
    pub fn new(mode: i32) -> Self {
        Self { mode, menu: None }
    }
}

impl SceCommand for SceCommandSwitchRs {
    fn blocks_script(&self) -> bool {
        self.mode == 13
    }

    fn world_map_open(&self) -> bool {
        self.mode == 13
    }

    fn update(&mut self, _: ComRc<ISceneManager>, ui: &Ui, state: &mut SceState, _: f32) -> bool {
        // 102(0) inside the destination returns to field rendering.
        if self.mode != 13 || state.asset_mgr().game() != crate::GameType::PAL3 {
            return true;
        }
        if self.menu.is_none() {
            let mask = state.global_state().persistent_state().world_destinations();
            if mask == 0 {
                state.show_mechanism_notice("尚未开启御剑飞行。".into());
                return true;
            }
            let vfs = state.asset_mgr().vfs();
            if vfs.open(SCRIPT).is_err() {
                state.show_mechanism_notice("缺少大地图数据。".into());
                return true;
            }
            let script = Rc::new(sce_load_from_file(vfs, SCRIPT));
            let ids = destinations(&script, mask);
            if ids.is_empty() {
                state.show_mechanism_notice("暂无可以到达的地点。".into());
                return true;
            }
            self.menu = Some(Box::new(Menu {
                script, ids, selection: 0, ready: false, held: None, background: Default::default(),
            }));
        }
        let menu = self.menu.as_mut().unwrap();
        match menu.frame(ui, state) {
            Action::Wait => return false,
            Action::Cancel => {}
            Action::Fly(id) => {
                state.context.start_world_route(menu.script.clone(), id, &mut state.global_state);
            }
        }
        true
    }
}

#[derive(Clone)]
struct Menu {
    script: Rc<SceFile>,
    ids: Vec<u32>,
    selection: usize,
    ready: bool,
    held: Option<usize>,
    background: Backdrop,
}

enum Action {
    Wait,
    Cancel,
    Fly(u32),
}

// The original background is six by four 256px pages. Decode one page
// per frame while the controls are already usable. Hold a single 768x512
// surface while open, not 24 full-resolution textures on the Vita.
#[derive(Default, Clone)]
struct Backdrop {
    next: usize,
    pixels: Vec<u8>,
    sprite: Option<ComRc<ISprite>>,
}

impl Backdrop {
    fn read_page(&mut self, assets: &AssetManager) -> Option<()> {
        let page = self.next;
        let name = format!("/basedata/basedata/ui/BigMap/Map/BigMap{page}.tga");
        let bytes = assets.vfs().read_to_end(name).ok()?;
        let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Tga).ok()?
            .into_rgb8();
        if img.dimensions() != (256, 256) {
            return None;
        }
        self.pixels.resize(768 * 512 * 4, 0);
        for y in 0..128 {
            let offset = ((page / 6 * 128 + y) * 768 + page % 6 * 128) * 4;
            for (x, to) in self.pixels[offset..offset + 512].chunks_exact_mut(4).enumerate() {
                let [r, g, b] = img.get_pixel(2 * x as u32, 2 * y as u32).0;
                to.copy_from_slice(&[r, g, b, 255]);
            }
        }
        self.next += 1;
        Some(())
    }

    fn draw(&mut self, ui: &Ui, assets: &AssetManager, art: &Art) {
        if self.next < 24 {
            if self.read_page(assets).is_none() {
                self.next = 24;
                self.pixels = Vec::new();
                return;
            }
            if self.next == 24 && let Ok(cache) = art.cache.try_borrow() {
                self.sprite = SpriteUploader::new(&*cache)
                    .upload(std::mem::take(&mut self.pixels), 768, 512);
            }
        }
        if let Some(tile) = self.sprite.as_ref().and_then(|s| art.tile(s)) {
            let [w, h] = ui.io().display_size;
            let height = h.max(w * 2. / 3.);
            let width = height * 1.5;
            tile.paint(&ui.get_foreground_draw_list(), [(w - width) / 2., (h - height) / 2.],
                [width, height]);
        }
    }
}

impl Menu {
    fn frame(&mut self, ui: &Ui, state: &SceState) -> Action {
        let input = state.input();
        let confirm = [Key::GamePadEast, Key::Space, Key::F];
        let cancel = [Key::GamePadSouth, Key::Escape];
        let pressed = |k| input.get_key_state(k).pressed();
        let ready = self.ready;
        let count = self.ids.len();
        let cols = count.div_ceil(8).max(3);
        let rows = count.div_ceil(cols);
        if !ready {
            self.ready = confirm.into_iter().chain(cancel).all(|k| input.get_key_state(k).is_up())
                && !ui.is_mouse_down(MouseButton::Left) && !ui.is_mouse_down(MouseButton::Right);
        } else if cancel.into_iter().any(pressed) || ui.is_mouse_clicked(MouseButton::Right) {
            return Action::Cancel;
        } else if pressed(Key::GamePadDPadLeft) || pressed(Key::Left) {
            self.selection = (self.selection + count - 1) % count;
        } else if pressed(Key::GamePadDPadRight) || pressed(Key::Right) {
            self.selection = (self.selection + 1) % count;
        } else if pressed(Key::GamePadDPadDown) || pressed(Key::Down) {
            self.selection += cols;
            if self.selection >= count {
                self.selection %= cols;
            }
        } else if pressed(Key::GamePadDPadUp) || pressed(Key::Up) {
            self.selection = if self.selection >= cols {
                self.selection - cols
            } else {
                self.selection + (count - 1 - self.selection) / cols * cols
            };
        } else if confirm.into_iter().any(pressed) {
            return Action::Fly(self.ids[self.selection]);
        }

        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::SMALL)
            .map(|id| ui.push_font(id));
        let [w, h] = ui.io().display_size;
        let scale = (w / 960.).min(h / 544.);
        let step = [142. * scale, 43. * scale];
        let size = [step[0] - 10. * scale, step[1] - 6. * scale];
        let top = (h - rows as f32 * step[1]) * 0.5;
        let origin = |i: usize| {
            let x = if i == count { 0. } else {
                (i % cols) as f32 - (cols as f32 - 1.) * 0.5
            };
            let y = if i == count { rows } else { i / cols };
            [w * 0.5 + x * step[0] - size[0] * 0.5, top + step[1] * y as f32]
        };
        let [mx, my] = ui.io().mouse_pos;
        let over = (0..=count).find(|&i| {
            let [x, y] = origin(i);
            mx >= x && mx < x + size[0] && my >= y && my < y + size[1]
        });
        if ready && ui.is_mouse_clicked(MouseButton::Left) {
            self.held = over;
        }
        if ui.is_mouse_released(MouseButton::Left)
            && let Some(i) = self.held.take().filter(|v| Some(*v) == over)
        {
            return if i == count { Action::Cancel } else { Action::Fly(self.ids[i]) };
        }
        if ready && ui.io().mouse_delta != [0., 0.]
            && let Some(i) = over.filter(|&i| i < count)
        {
            self.selection = i;
        }

        let art = state.asset_mgr().ui_art();
        if let Some(art) = art.as_deref() {
            self.background.draw(ui, state.asset_mgr(), art);
        }
        let draw = ui.get_foreground_draw_list();
        draw.add_rect([0., 0.], [w, h], [0.01, 0.08, 0.1, 0.56]).filled(true).build();
        let centered = |text: &str, x: f32, y: f32, color: [f32; 4]| {
            let [tw, th] = ui.calc_text_size(text);
            draw.add_text([(x - 0.5 * tw).round(), (y - 0.5 * th).round()], color, text);
        };
        centered("御剑飞行", w * 0.5, top - step[1] * 0.65, [1., 0.95, 0.6, 1.]);
        let button = |v| art.as_ref()?.atlas(&format!("subgame/hockshop/control/rawbtn{v}.tga"));
        let buttons = [button(0), button(1), button(2)];
        for i in 0..=count {
            let label = if i == count {
                "返回"
            } else {
                let name = &self.script.procs[&self.ids[i]].name;
                name.strip_prefix("从大地图进入").unwrap_or(name)
            };
            let [x, y] = origin(i);
            let style = if self.held == Some(i) && over == Some(i) { 2 }
                else if i == self.selection { 1 } else { 0 };
            if let Some(tile) = buttons[style] {
                tile.paint(&draw, [x, y], size);
            } else {
                let color = if style == 0 { [0.68, 0.92, 0.88, 1.] } else { [1., 0.86, 0.44, 1.] };
                draw.add_rect([x, y], [x + size[0], y + size[1]], color).filled(true).build();
            }
            centered(label, x + 0.5 * size[0], y + 0.5 * size[1], [0.01, 0.08, 0.08, 1.]);
        }
        Action::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::states::persistent_state::PersistentState;

    #[test]
    fn older_slots_rebuild_only_selectable_world_routes() {
        for (story, count) in [
            (110900, 0), (111000, 22), (120100, 23), (130200, 24), (130400, 25),
            (131100, 26), (140200, 27), (140600, 28), (150900, 29),
        ] {
            let mut state = PersistentState::new("old-slot".into());
            state.set_global(i16::MIN, story);
            let mask = state.world_destinations();
            assert_eq!(mask.count_ones(), count);
            assert_eq!(city_flight("Q16", "Q16", mask), story >= 131100);
            assert!(!city_flight("Q08", "qn01", mask));
            assert!(!city_flight("M23", "1", mask));
            for id in [6, 7, 13, 15, 21, 25, 26, 27, 34] {
                assert_eq!(mask & (1u64 << id), 0);
            }
            state.set_world_destination(33, 1);
            state.set_world_destination(16, 2);
            state.set_world_destination(-1, 2);
            state.set_world_destination(64, 2);
            let saved = serde_json::to_vec(&state).unwrap();
            let loaded: PersistentState = serde_json::from_slice(&saved).unwrap();
            assert_eq!(loaded.world_destinations(), (mask & !(1u64 << 33)) | 1u64 << 16);
        }
    }

    #[test]
    #[ignore = "requires original PAL3_ASSET_PATH"]
    fn shipped_world_map_script_and_background() {
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let script = sce_load_from_file(assets.vfs(), SCRIPT);
        let choices = destinations(&script, u64::MAX);
        assert_eq!(choices.len(), 36);
        for id in choices {
            let name = &script.procs[&id].name;
            assert!(name.starts_with("从大地图进入"), "{id}: {name}");
        }
        assert_eq!(destinations(&script, (1 << 14) | (1 << 6)), [114]);
        let mut background = Backdrop::default();
        for _ in 0..24 {
            background.read_page(&assets).unwrap();
        }
        assert_eq!(background.next, 24);
        assert_eq!(background.pixels.len(), 768 * 512 * 4);
        assert!(background.pixels.chunks_exact(4).all(|p| p[3] == 255));
    }
}
