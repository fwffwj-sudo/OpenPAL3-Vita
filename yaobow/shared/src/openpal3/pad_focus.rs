//! Gamepad focus for immediate-mode lists. Navigate the previous frame's
//! enabled IDs, then revalidate against the controls actually drawn this frame.
use imgui::Ui;

#[derive(Clone, Debug, Default)]
pub(crate) struct PadFocus<T> {
    entries: Vec<T>,
    current: Option<T>,
    confirm: bool,
    moved: bool,
    navigating: bool,
}

impl<T: Copy + Eq + Default> PadFocus<T> {
    pub fn begin(&mut self, step: i32, confirm: bool) {
        let index = self.entries.iter().position(|id| Some(*id) == self.current);
        self.moved = step != 0;
        self.navigating |= self.moved || confirm;
        self.confirm = confirm && index.is_some() && !self.moved;
        self.current = index.map(|i| {
            let next = (i as i32 + step).rem_euclid(self.entries.len() as i32);
            self.entries[next as usize]
        });
        self.entries.clear();
    }

    pub fn focused(&self, id: T) -> bool {
        self.current == Some(id)
    }

    /// Call immediately after the corresponding ImGui widget.
    pub fn item(&mut self, ui: &Ui, id: T, enabled: bool) -> bool {
        if !enabled {
            return false;
        }
        self.entries.push(id);
        if self.current.is_none() {
            self.current = Some(id);
        }
        if !self.focused(id) || ui.io().mouse_draw_cursor {
            return false;
        }
        if self.moved && ui.scroll_max_y() > 0. {
            ui.set_scroll_here_y();
        }
        if !ui.is_item_visible() {
            if self.confirm {
                ui.set_scroll_here_y();
            }
            return false;
        }
        if cfg!(vita) || self.navigating {
            ui.get_window_draw_list()
                .add_rect(ui.item_rect_min(), ui.item_rect_max(), [0.25, 0.95, 1., 1.])
                .thickness(2.)
                .build();
        }
        std::mem::take(&mut self.confirm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_targets_never_redirect_or_repeat_a_confirmation() {
        let _lock = crate::openpal3::combat::trial::TRIAL_UI.lock().unwrap();
        let mut focus = PadFocus::<(u32, usize)>::default();
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.io_mut().display_size = [960., 544.];
        ctx.fonts().build_rgba32_texture();
        let mut frame = |step, confirm, group| {
            focus.begin(step, confirm);
            let ui = ctx.frame();
            let mut result = vec![];
            ui.window("targets").size([320., 200.], imgui::Condition::Always).build(|| {
                for (id, enabled) in [((1, 5), true), ((1, 6), false), ((2, 0), group)] {
                    ui.button(format!("{id:?}"));
                    if focus.item(ui, id, enabled) {
                        result.push(id);
                    }
                }
            });
            ctx.render();
            result
        };
        assert!(frame(0, true, true).is_empty());
        assert!(frame(1, false, true).is_empty());
        assert_eq!(frame(0, true, true), [(2, 0)]);
        assert!(frame(0, true, false).is_empty());
        assert!(frame(0, true, false).is_empty());
        assert_eq!(frame(0, true, false), [(1, 5)]);
    }
}
