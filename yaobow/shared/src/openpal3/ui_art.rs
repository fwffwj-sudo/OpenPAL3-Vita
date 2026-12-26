//! Runtime artwork shared by immediate-mode PAL3 screens. Keep the sprite
//! alive for as long as its texture is referenced; never extract CPK files.
use super::{asset_manager::AssetManager, comdef::IPal3UiAtlas};
use common::store_ext::StoreExt2;
use crosscom::ComRc;
use imgui::{TextureId, Ui};
use radiance_scripting::{
    comdef::services::ISprite,
    services::{sprite::SpriteUploader, texture_cache::ImguiTextureCache},
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

pub(crate) struct Art {
    pub cache: Rc<RefCell<ImguiTextureCache>>,
    atlas: ComRc<IPal3UiAtlas>,
    loose: RefCell<HashMap<String, Option<ComRc<ISprite>>>>,
}

impl AssetManager {
    pub fn install_ui_art(
        &self,
        cache: Rc<RefCell<ImguiTextureCache>>,
        atlas: ComRc<IPal3UiAtlas>,
    ) {
        if self.game() == crate::GameType::PAL3 {
            self.art.replace(Some(Rc::new(Art {
                cache,
                atlas,
                loose: Default::default(),
            })));
        }
    }

    pub(crate) fn ui_art(&self) -> Option<Rc<Art>> {
        self.art.borrow().clone()
    }
}

impl Art {
    pub fn atlas(&self, name: &str) -> Option<Tile> {
        self.tile(&self.atlas.sprite(name)?)
    }

    pub fn tile(&self, sprite: &ComRc<ISprite>) -> Option<Tile> {
        Some(Tile {
            id: self
                .cache
                .try_borrow_mut()
                .ok()?
                .resolve(sprite.com_id() as i64)?,
            uv: [sprite.u0(), sprite.v0(), sprite.u1(), sprite.v1()],
            size: [sprite.width() as f32, sprite.height() as f32],
        })
    }

    // Loose controls use power-of-two backing images with different amounts
    // of transparent padding. Only the visible rectangle is a click target.
    pub fn loose(&self, assets: &AssetManager, name: &str) -> Option<Tile> {
        if !self.loose.borrow().contains_key(name) {
            let uploader = SpriteUploader::new(&*self.cache.try_borrow().ok()?);
            let sprite = load_visible(assets, name).and_then(|image| {
                let (w, h) = image.dimensions();
                uploader.upload(image.into_raw(), w, h)
            });
            self.loose.borrow_mut().insert(name.to_owned(), sprite);
        }
        self.tile(self.loose.borrow().get(name)?.as_ref()?)
    }
}

fn load_visible(assets: &AssetManager, name: &str) -> Option<image::RgbaImage> {
    let bytes = assets
        .vfs()
        .read_to_end(format!("/basedata/basedata/ui/{name}.tga"))
        .ok()?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Tga)
        .ok()?
        .to_rgba8();
    let (mut left, mut top) = image.dimensions();
    let (mut right, mut bottom) = (0, 0);
    for (x, y, p) in image.enumerate_pixels() {
        if p[3] != 0 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    (right > left && bottom > top).then(|| {
        image::imageops::crop_imm(&image, left, top, right - left, bottom - top).to_image()
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Tile {
    pub id: TextureId,
    pub size: [f32; 2],
    pub uv: [f32; 4],
}

impl Tile {
    pub fn paint(self, draw: &imgui::DrawListMut<'_>, [x, y]: [f32; 2], [w, h]: [f32; 2]) {
        let [u, v, s, t] = self.uv;
        draw.add_image(self.id, [x, y], [x + w, y + h])
            .uv_min([u, v])
            .uv_max([s, t])
            .build();
    }

    pub fn crop(self, x: f32, y: f32, w: f32, h: f32) -> Self {
        let [u, v, s, t] = self.uv;
        let dx = (s - u) / self.size[0];
        let dy = (t - v) / self.size[1];
        Self {
            id: self.id,
            size: [w, h],
            uv: [u + x * dx, v + y * dy, u + (x + w) * dx, v + (y + h) * dy],
        }
    }

    pub fn fraction(mut self, value: f32) -> Self {
        let f = value.clamp(0., 1.);
        self.uv[2] = self.uv[0] + (self.uv[2] - self.uv[0]) * f;
        self.size[0] *= f;
        self
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Canvas {
    pub origin: [f32; 2],
    pub scale: f32,
}

impl Canvas {
    pub fn new(ui: &Ui) -> Self {
        let [w, h] = ui.io().display_size;
        let scale = (w / 800.).min(h / 600.).max(0.001);
        Self {
            origin: [(w - 800. * scale) * 0.5, (h - 600. * scale) * 0.5],
            scale,
        }
    }
    pub fn pos(self, x: f32, y: f32) -> [f32; 2] {
        [
            self.origin[0] + x * self.scale,
            self.origin[1] + y * self.scale,
        ]
    }
    pub fn paint(self, ui: &Ui, tile: Tile, x: f32, y: f32) {
        tile.paint(
            &ui.get_background_draw_list(),
            self.pos(x, y),
            tile.size.map(|n| n * self.scale),
        );
    }
    pub fn hit(self, ui: &Ui, x: f32, y: f32, w: f32, h: f32) -> bool {
        let [mx, my] = ui.io().mouse_pos;
        let [l, t] = self.pos(x, y);
        mx >= l && mx < l + w * self.scale && my >= t && my < t + h * self.scale
    }
}

#[cfg(test)]
pub(crate) mod fixture;
