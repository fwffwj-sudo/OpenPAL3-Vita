use crate::openpal3::{
    asset_manager::AssetManager,
    ui_art::{Flex, Tile},
};
use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::{Condition, MouseButton, Ui};
use radiance::{comdef::ISceneManager, input::Key};

const NUMBER_KEYS: [Key; 10] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
    Key::Num0,
];
const RELEASE_KEYS: [Key; 2] = [Key::GamePadEast, Key::GamePadSouth];

#[derive(Debug, Clone)]
pub struct SceCommandDlgSel {
    list: Vec<String>,
    highlighted: usize,
    input_ready: bool,
}

impl SceCommand for SceCommandDlgSel {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        let Some(selection) = self.choose(ui, state) else {
            return false;
        };
        state.context_mut().current_proc_context_mut().set_dlgsel(selection as i32);
        true
    }
}

impl SceCommandDlgSel {
    // A recipe lesson also uses this picker, but must not overwrite
    // the script's previous dialogue result or require a caller frame.
    pub(super) fn choose(&mut self, ui: &Ui, state: &SceState) -> Option<usize> {
        let [window_width, window_height] = ui.io().display_size;
        let input = state.input();
        let pressed = |key| input.get_key_state(key).pressed();
        let ready = self.input_ready;
        if !ready {
            self.input_ready = !ui.is_mouse_down(MouseButton::Left)
                && !ui.is_mouse_released(MouseButton::Left)
                && RELEASE_KEYS
                    .iter()
                    .all(|&key| input.get_key_state(key).is_up());
        }
        if ready && pressed(Key::GamePadDPadUp) {
            self.highlighted = self.highlighted.saturating_sub(1);
        } else if ready && pressed(Key::GamePadDPadDown) {
            self.highlighted = (self.highlighted + 1).min(self.list.len().saturating_sub(1));
        }

        let skin = ChoiceSkin::load(state.asset_mgr());
        let mut clicked = None;
        let window = ui.window("DlgSel");
        let window = if skin.is_some() {
            window.bg_alpha(0.)
        } else {
            window
        };
        window
            .collapsible(false)
            .title_bar(false)
            .resizable(false)
            .always_auto_resize(true)
            .position_pivot([0.5, 0.5])
            .position([window_width / 2., window_height / 2.], Condition::Always)
            .build(|| {
                let _font_token = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
                    .map(|f| ui.push_font(f));
                let _disabled = ui.begin_disabled(!ready);
                if let Some(skin) = &skin {
                    clicked = skin.draw(ui, &self.list, self.highlighted);
                } else {
                    for (index, text) in self.list.iter().enumerate() {
                        let _id = ui.push_id_usize(index);
                        if ui
                            .selectable_config(text)
                            .selected(index == self.highlighted)
                            .size([0., 36.])
                            .build()
                        {
                            clicked = Some(index);
                        }
                    }
                }
                #[cfg(target_os = "vita")]
                ui.text("方向键选择，○确定，也可轻点选项");
            });

        let numbered = NUMBER_KEYS
            .iter()
            .take(self.list.len())
            .position(|&key| pressed(key));
        // PAL3 has no generic cancel branch. Never invent a script result for ×.
        let confirm = pressed(Key::GamePadEast)
            || (state.asset_mgr().game() != crate::GameType::PAL3 && pressed(Key::GamePadSouth));
        let confirmed = (ready && confirm && !self.list.is_empty()).then_some(self.highlighted);
        drop(input);
        let selection = clicked
            .or(numbered)
            .or(confirmed)
            // Preserve the agent's existing choice under fast-forward.
            .or_else(|| state.fast_forward().then_some(0));
        let selection = selection?;
        #[cfg(target_os = "vita")]
        log::info!(
            "PAL3 selected dialogue option {} of {}",
            selection + 1,
            self.list.len()
        );
        Some(selection)
    }

    pub fn new(mut list: Vec<String>) -> Self {
        list.reverse();
        Self {
            list,
            highlighted: 0,
            input_ready: false,
        }
    }
}

struct ChoiceSkin {
    frame: Flex,
    selection: Tile,
}

impl ChoiceSkin {
    fn load(assets: &AssetManager) -> Option<Self> {
        Some(Self {
            frame: Flex::load(assets, "dlg")?,
            selection: assets.ui_art()?.loose(assets, "scene/selpic")?,
        })
    }

    fn draw(&self, ui: &Ui, labels: &[String], highlighted: usize) -> Option<usize> {
        let [x, y] = ui.cursor_screen_pos();
        let width = labels
            .iter()
            .map(|s| ui.calc_text_size(s)[0])
            .fold(220., f32::max)
            + 80.;
        let row = ui.text_line_height().max(24.) + 12.;
        let size = [width, 52. + labels.len() as f32 * row];
        self.frame
            .paint(&ui.get_window_draw_list(), [x, y], size, 40.);
        let mut clicked = None;
        for (i, text) in labels.iter().enumerate() {
            let pos = [x + 28., y + 26. + row * i as f32];
            ui.set_cursor_screen_pos(pos);
            let region = [width - 56., row - 2.];
            if ui.invisible_button(format!("##choice-{i}"), region) {
                clicked = Some(i);
            }
            let draw = ui.get_window_draw_list();
            if highlighted == i || ui.is_item_hovered() {
                self.selection.paint(&draw, pos, region);
            }
            let [w, h] = ui.calc_text_size(text);
            draw.add_text(
                [x + (width - w) * 0.5, pos[1] + (region[1] - h) * 0.5],
                [1., 0.95, 0.78, 1.],
                text,
            );
        }
        ui.set_cursor_screen_pos([x, y]);
        ui.dummy(size);
        clicked
    }
}

#[test]
#[ignore = "local PAL3_ASSET_PATH"]
fn shipped_choices_draw_flex_and_block_the_triggering_click() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let skin = ChoiceSkin::load(&assets).unwrap();
    assert_eq!(skin.selection.size, [128., 14.]);
    assert!(Flex::load(&assets, "absent").is_none());
    let mut ctx = imgui::Context::create();
    ctx.set_ini_filename(None);
    ctx.io_mut().display_size = [960., 544.];
    ctx.fonts().build_rgba32_texture();
    let choices = SceCommandDlgSel::new(vec!["second".into(), "first".into()]);
    let mut tick = |down, ready: bool| {
        ctx.io_mut().mouse_pos = [220., 180.];
        ctx.io_mut().mouse_down[0] = down;
        let ui = ctx.frame();
        let clicked = ui
            .window("dialog")
            .position([50., 50.], Condition::Always)
            .size([520., 400.], Condition::Always)
            .build(|| {
                let _disabled = ui.begin_disabled(!ready);
                ui.set_cursor_screen_pos([100., 100.]);
                skin.draw(ui, &choices.list, 0)
            })
            .unwrap();
        let data = ctx.render();
        assert!(data.draw_lists().flat_map(|l|l.commands()).any(|cmd|
            matches!(cmd,imgui::DrawCmd::Elements {cmd_params,..} if cmd_params.texture_id==skin.selection.id)));
        clicked
    };
    assert_eq!(tick(false, false), None);
    assert_eq!(tick(true, false), None);
    assert_eq!(tick(false, false), None);
    assert_eq!(tick(true, true), None);
    assert_eq!(tick(false, true), Some(1));
}
