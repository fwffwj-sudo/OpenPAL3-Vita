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
}

impl ImguiPlatform {
    pub fn new(context: Rc<RefCell<Context>>, _platform: &mut Platform) -> Rc<RefCell<Self>> {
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
        }))
    }

    pub fn new_frame(&mut self) {
        let Some(panel) = self.touch_panel.as_ref() else {
            return;
        };
        let mut data: SceTouchData = unsafe { std::mem::zeroed() };
        let count = unsafe { sceTouchPeek(SCE_TOUCH_PORT_FRONT, &mut data, 1) };
        if count <= 0 {
            // A failed poll carries no information about the active touch.
            return;
        }
        let reports = &data.report[..(data.reportNum as usize).min(data.report.len())];
        let selected = match self.contact {
            Some(id) => reports.iter().find(|report| report.id == id),
            None => reports.first(),
        };
        let mut context = self.context.borrow_mut();
        let io = context.io_mut();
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

    pub fn prepare_render(&self, _ui: &imgui::Ui) {}

    fn set_display_size(context: &Rc<RefCell<Context>>) {
        let mut context = context.borrow_mut();
        context.io_mut().display_size = [960., 544.];
    }
}
