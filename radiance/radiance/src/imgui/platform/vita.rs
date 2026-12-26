use std::{cell::RefCell, rc::Rc};

use imgui::Context;
use vitasdk_sys::psp2::touch::{
    SceTouchData, SceTouchPanelInfo, SceTouchPortType::SCE_TOUCH_PORT_FRONT,
    SceTouchSamplingState::SCE_TOUCH_SAMPLING_STATE_START, sceTouchGetPanelInfo, sceTouchPeek,
    sceTouchSetSamplingState,
};

use crate::application::Platform;

pub struct ImguiPlatform {
    context: Rc<RefCell<Context>>,
    touch_panel: Option<SceTouchPanelInfo>,
    contact: Option<u8>,
    pointer: Rc<RefCell<crate::input::pad_pointer::PadPointer>>,
}

impl ImguiPlatform {
    pub fn new(context: Rc<RefCell<Context>>, platform: &mut Platform) -> Rc<RefCell<Self>> {
        Self::set_display_size(&context);
        let touch_panel = unsafe {
            let mut panel: SceTouchPanelInfo = std::mem::zeroed();
            (sceTouchSetSamplingState(SCE_TOUCH_PORT_FRONT, SCE_TOUCH_SAMPLING_STATE_START) >= 0
                && sceTouchGetPanelInfo(SCE_TOUCH_PORT_FRONT, &mut panel) >= 0
                && panel.maxDispX > panel.minDispX
                && panel.maxDispY > panel.minDispY)
                .then_some(panel)
        };
        log::info!("vita: front touchscreen available={}", touch_panel.is_some());
        Rc::new(RefCell::new(Self {
            context,
            touch_panel,
            contact: None,
            pointer: platform.pad_pointer.clone(),
        }))
    }

    pub fn new_frame(&mut self) {
        let mut context = self.context.borrow_mut();
        let io = context.io_mut();
        let mut pointer = self.pointer.borrow_mut();
        let Some(panel) = self.touch_panel.as_ref() else {
            pointer.apply(io, false);
            return;
        };
        let mut data: SceTouchData = unsafe { std::mem::zeroed() };
        let count = unsafe { sceTouchPeek(SCE_TOUCH_PORT_FRONT, &mut data, 1) };
        if count <= 0 {
            // A failed touch poll must not stall an independent pad drag.
            pointer.apply(io, self.contact.is_some());
            return;
        }
        let reports = &data.report[..(data.reportNum as usize).min(data.report.len())];
        let selected = match self.contact {
            Some(id) => reports.iter().find(|report| report.id == id),
            None => reports.first(),
        };
        if pointer.apply(io, self.contact.is_some() || selected.is_some()) {
            return;
        }
        if let Some(touch) = selected {
            let to_display = |coord, min, max, extent: f32| {
                let fraction = (f32::from(coord) - f32::from(min))
                    / (f32::from(max) - f32::from(min));
                (fraction * extent).clamp(0., extent - 1.)
            };
            io.add_mouse_pos_event([
                to_display(touch.x, panel.minDispX, panel.maxDispX, io.display_size[0]),
                to_display(touch.y, panel.minDispY, panel.maxDispY, io.display_size[1]),
            ]);
            if self.contact.is_none() {
                io.add_mouse_button_event(imgui::MouseButton::Left, true);
            }
            self.contact = Some(touch.id);
        } else if self.contact.take().is_some() {
            // Process release at the last touch position so UI buttons receive it.
            io.add_mouse_button_event(imgui::MouseButton::Left, false);
        }
    }

    pub fn prepare_render(&self, ui: &imgui::Ui) {
        if self.pointer.borrow().showing_help() {
            let hint = "右摇杆移动  方向键微调  ○点击或拖动  L/R滚动  SELECT退出光标";
            let [w, h] = ui.calc_text_size(hint);
            let x = (ui.io().display_size[0] - w) * 0.5;
            let draw = ui.get_foreground_draw_list();
            draw.add_rect([x - 8., 4.], [x + w + 8., h + 14.], [0., 0., 0., 0.85])
                .filled(true).build();
            draw.add_text([x, 9.], [1., 1., 1., 1.], hint);
        }
    }

    fn set_display_size(context: &Rc<RefCell<Context>>) {
        let mut context = context.borrow_mut();
        context.io_mut().display_size = [960., 544.];
    }
}
