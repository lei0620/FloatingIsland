//! The island mascot and its optional desktop window share one appearance and reaction state.
use crate::{app::{App, Cmd}, extras::{setting_row, settings_card, settings_hint, settings_label}, model, paint::Card, pet::PetState};
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use std::{io::{Cursor, Read}, path::{Path, PathBuf}, sync::mpsc, time::Duration};

pub(crate) const SETTINGS_TAB: usize = 16;
const WINDOW_SIZE: Vec2 = egui::vec2(124.0, 126.0);
const MAX_FILE: u64 = 12 * 1024 * 1024;
const PANDA: &[u8] = include_bytes!("../assets/pet/red-panda.png");

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Avatar { #[default] Classic, Panda, Custom }

impl Avatar {
    pub(crate) fn key(self) -> &'static str {
        match self { Self::Classic => "classic", Self::Panda => "panda", Self::Custom => "custom" }
    }
    pub(crate) fn parse(key: &str) -> Self {
        match key { "panda" => Self::Panda, "custom" => Self::Custom, _ => Self::Classic }
    }
    fn label(self) -> &'static str {
        match self { Self::Classic => "岛仔", Self::Panda => "栗栗", Self::Custom => "我的图片" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_import_owns_the_scaled_pixels_and_rejects_invalid_replacements() {
        let dir = std::env::temp_dir().join(format!("floating-pet-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("chosen.png");
        let stored = dir.join("pet/portrait.png");
        let mut original = image::RgbaImage::from_pixel(800, 400, image::Rgba([85, 140, 60, 255]));
        original.put_pixel(0, 0, image::Rgba([0; 4]));
        original.save(&source).unwrap();
        assert_eq!(store_portrait(&source, &stored).unwrap().dimensions(), (256, 128));
        std::fs::remove_file(&source).unwrap();
        assert_eq!(read_portrait(&stored).unwrap().dimensions(), (256, 128));
        let expected = std::fs::read(&stored).unwrap();
        for bytes in [&b"not an image"[..], &PANDA[..20]] {
            std::fs::write(&source, bytes).unwrap();
            assert!(store_portrait(&source, &stored).is_err());
            assert_eq!(std::fs::read(&stored).unwrap(), expected);
        }
        image::RgbaImage::new(3, 3).save(&source).unwrap();
        assert!(store_portrait(&source, &stored).is_err());
        image::RgbaImage::new(4097, 1).save(&source).unwrap();
        assert!(store_portrait(&source, &stored).is_err());
        assert_eq!(std::fs::read(&stored).unwrap(), expected);
        std::fs::remove_file(source).unwrap();
        for (extension, format) in [("jpg", image::ImageFormat::Jpeg), ("webp", image::ImageFormat::WebP)] {
            let file = dir.join(format!("chosen.{extension}"));
            image::RgbImage::new(4, 7).save_with_format(&file, format).unwrap();
            assert_eq!(read_portrait(&file).unwrap().dimensions(), (4, 7));
            std::fs::remove_file(file).unwrap();
        }
    }

    #[test]
    fn old_settings_keep_island_behavior_and_round_trip_desktop_appearance() {
        let mut settings = model::Settings::from_pairs([("pet".into(), "0".into()), ("minimal".into(), "1".into())]);
        assert!(!settings.pet && settings.minimal && !settings.desktop_pet);
        assert_eq!(settings.pet_avatar, Avatar::Classic);
        assert_eq!(settings.pet_name, "小浮");
        settings.desktop_pet = true;
        settings.pet_avatar = Avatar::Custom;
        settings.pet_position = Some([-250, 120]);
        let restored = model::Settings::from_pairs(settings.pairs());
        assert_eq!(restored.pet_position, settings.pet_position);
        assert_eq!(restored.pet_avatar, Avatar::Custom);
        assert!(restored.desktop_pet && restored.minimal && !restored.pet);
        let unknown = model::Settings::from_pairs([("pet_avatar".into(), "future".into()), ("pet_position".into(), "bad".into())]);
        assert_eq!(unknown.pet_avatar, Avatar::Classic);
        assert_eq!(unknown.pet_position, None);
    }

    #[test]
    fn nickname_is_independent_of_appearance_and_safe_in_line_settings() {
        for avatar in [Avatar::Classic, Avatar::Panda, Avatar::Custom] {
            let settings = model::Settings::from_pairs([
                ("pet_name".into(), "  浮=云🌙\n  ".into()),
                ("pet_avatar".into(), avatar.key().into()),
            ]);
            assert_eq!(settings.pet_name, "浮=云🌙");
            let restored = model::Settings::from_pairs(settings.pairs());
            assert_eq!(restored.pet_avatar, avatar);
            assert_eq!(restored.pet_name, settings.pet_name);
        }
        assert_eq!(model::normalized_pet_name(" \t "), "小浮");
        assert_eq!(model::normalized_pet_name("阿\r\n浮"), "阿浮");
        assert_eq!(model::normalized_pet_name(&"浮".repeat(30)).chars().count(), model::PET_NAME_LIMIT);
    }
}

type ImportResult = Result<image::RgbaImage, String>;
fn portrait_path() -> PathBuf { model::config_dir().join("pet").join("portrait.png") }

fn read_portrait(path: &Path) -> ImportResult {
    let mut bytes = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .map_err(|_| "无法读取图片，请重新选择文件")?;
    if bytes.len() as u64 > MAX_FILE { return Err("请选择 12 MB 以内的图片".into()); }
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()
        .map_err(|_| "无法识别图片格式")?;
    if !matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)) {
        return Err("支持 PNG、JPEG 和 WebP 图片".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    use image::ImageDecoder;
    let invalid = "图片无法解码，请选择完整且不超过 4096 × 4096 的图片";
    let mut decoder = reader.into_decoder().map_err(|_| invalid)?;
    if decoder.total_bytes() > 96 * 1024 * 1024 { return Err(invalid.into()); }
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|_| invalid)?;
    image.apply_orientation(orientation);
    let pixels = if image.width().max(image.height()) > 256 { image.thumbnail(256, 256) } else { image }.into_rgba8();
    if pixels.pixels().all(|p| p[3] == 0) { return Err("图片完全透明，请选择可见的形象".into()); }
    Ok(pixels)
}

fn store_portrait(source: &Path, destination: &Path) -> ImportResult {
    let pixels = read_portrait(source)?;
    let mut png = Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).map_err(|_| "图片转换失败")?;
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "无法创建桌宠图片目录")?;
    }
    model::atomic_write(destination, png.get_ref()).map_err(|_| "无法保存图片，请检查数据目录的写入权限")?;
    Ok(pixels)
}

#[derive(Default)]
pub(crate) struct Companion {
    panda: Option<egui::TextureHandle>,
    custom: Option<Result<egui::TextureHandle, String>>,
    importing: Option<mpsc::Receiver<ImportResult>>,
    message: String,
    pub(crate) name_draft: Option<String>,
    opened: bool,
    drag: Option<Drag>,
}

struct Drag {
    window_origin: Pos2,
    grab_offset: Vec2,
    moved: bool,
}

fn screen_pointer(ctx: &egui::Context) -> Option<Pos2> {
    #[cfg(windows)]
    {
        use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) }.is_ok() {
            return Some(egui::pos2(point.x as f32, point.y as f32));
        }
    }
    let ppp = ctx.pixels_per_point();
    ctx.input(|i| Some((i.viewport().outer_rect?.min + i.pointer.latest_pos()?.to_vec2()) * ppp))
}

fn texture(ctx: &egui::Context, name: &str, pixels: image::RgbaImage) -> egui::TextureHandle {
    let size = [pixels.width() as usize, pixels.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw());
    let handle = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
    crate::skin_paint::mark_colored(handle.id());
    handle
}

impl Companion {
    fn texture(&mut self, ctx: &egui::Context, avatar: Avatar) -> Option<&egui::TextureHandle> {
        match avatar {
            Avatar::Classic => None,
            Avatar::Panda => Some(self.panda.get_or_insert_with(|| {
                let pixels = image::load_from_memory(PANDA).expect("bundled panda PNG").into_rgba8();
                texture(ctx, "pet-panda", pixels)
            })),
            Avatar::Custom => self.custom.get_or_insert_with(|| {
                read_portrait(&portrait_path()).map(|pixels| texture(ctx, "pet-custom", pixels))
            }).as_ref().ok(),
        }
    }
}

fn status(state: PetState) -> &'static str {
    match state {
        PetState::Awake => "陪着你", PetState::Curious => "在看你", PetState::Waking => "醒来啦",
        PetState::Happy => "好开心", PetState::Satisfied => "喝到水啦", PetState::Music => "听歌中",
        PetState::Worried => "留意设备状态", PetState::Focused => "专注中",
        PetState::Dozing => "打个盹", PetState::Sleeping => "睡着了",
    }
}

impl App {
    pub fn import_pet_image(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.companion.importing.is_some() { return; }
        let destination = portrait_path();
        let (tx, rx) = mpsc::channel();
        self.companion.message.clear();
        self.companion.importing = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(store_portrait(&path, &destination));
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
    }

    pub fn pet_picker_failed(&mut self) { self.companion.message = "无法打开图片选择器，请重试".into(); }

    fn poll_portrait(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.companion.importing else { return; };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("图片导入中断，请重试".into()),
        };
        self.companion.importing = None;
        self.companion.message = match result {
            Ok(pixels) => {
                self.companion.custom = Some(Ok(texture(ctx, "pet-custom", pixels)));
                if self.select_pet_avatar(Avatar::Custom).is_ok() {
                    "图片已保存并应用".into()
                } else { "图片已保存，切换失败。请检查设置文件的写入权限后重试。".into() }
            }
            Err(error) => error,
        };
    }

    fn select_pet_avatar(&mut self, avatar: Avatar) -> std::io::Result<()> {
        let previous = self.settings.pet_avatar;
        if previous == avatar { return Ok(()); }
        self.settings.pet_avatar = avatar;
        if let Err(error) = self.settings.try_save() {
            self.settings.pet_avatar = previous;
            return Err(error);
        }
        Ok(())
    }

    fn draw_portrait(&mut self, ui: &egui::Ui, painter: &egui::Painter, rect: Rect) -> bool {
        let state = self.pet.state;
        let t = self.t as f32;
        let Some(handle) = self.companion.texture(ui.ctx(), self.settings.pet_avatar) else { return false; };
        let mut dy = 0.0;
        if crate::bar_layout::animations_enabled() {
            dy = match state {
                PetState::Happy | PetState::Satisfied => -(t * 8.0).sin().abs() * 0.075,
                PetState::Music => (t * 4.0).sin() * 0.035,
                PetState::Focused | PetState::Sleeping | PetState::Dozing => 0.0,
                _ => (t * 1.6).sin() * 0.012,
            } * rect.height();
        }
        let size = handle.size_vec2();
        let fit = (rect.width() / size.x).min(rect.height() / size.y);
        let target = Rect::from_center_size(rect.center() + egui::vec2(0.0, dy), size * fit);
        painter.image(handle.id(), target, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        true
    }

    pub(crate) fn draw_island_pet(&mut self, c: &Card, cx: f32) {
        if !self.draw_portrait(c.ui, &c.painter, c.rect(cx - 14.0, 2.0, 28.0, 26.0)) {
            self.pet.draw(c, cx, self.t, self.skin_palette());
        }
    }

    fn draw_large_pet(&mut self, ui: &egui::Ui, rect: Rect) {
        if !self.draw_portrait(ui, ui.painter(), rect) {
            let center = rect.center();
            let scale = rect.width().min(rect.height()) / 48.0;
            let pane = Rect::from_center_size(center, egui::vec2(48.0, 30.0) * scale);
            ui.painter().rect_filled(pane, 15.0 * scale, Color32::from_rgb(36, 41, 50));
            let card = Card::new(ui, pane.min, pane).scaled(0.0, 0.0, scale);
            self.pet.draw(&card, 24.0, self.t, None);
        }
    }

    pub fn open_pet_settings(&mut self) { self.settings_tab = SETTINGS_TAB; self.open_settings(); }

    /// Work in desktop pixels so moving the window never moves the coordinate system of the grab.
    fn move_desktop_pet(&mut self, ctx: &egui::Context, response: &egui::Response) -> bool {
        let ppp = ctx.pixels_per_point();
        let (pressed, down, origin, press) = ctx.input(|i| (
            i.pointer.primary_pressed(), i.pointer.primary_down(), i.viewport().outer_rect.map(|r| r.min),
            i.pointer.press_origin(),
        ));
        if pressed && response.is_pointer_button_down_on() {
            if let (Some(origin), Some(press)) = (origin, press) {
                self.companion.drag = Some(Drag { window_origin: origin * ppp, grab_offset: press.to_vec2() * ppp, moved: false });
            }
        }
        let Some(drag) = &mut self.companion.drag else { return false; };
        let Some(pointer) = screen_pointer(ctx) else {
            if !down { self.companion.drag = None; }
            return false;
        };
        let position = pointer - drag.grab_offset;
        drag.moved |= position.distance(drag.window_origin) > 4.0 * ppp;
        let moved = drag.moved;
        if moved {
            let physical = [position.x.round() as i32, position.y.round() as i32];
            let target = if down { position / ppp } else {
                crate::settings_window::pet_origin(Some(physical), WINDOW_SIZE, ctx).unwrap_or(position / ppp)
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(target));
            if !down {
                let target = target * ppp;
                self.settings.pet_position = Some([target.x.round() as i32, target.y.round() as i32]);
                if self.settings.try_save().is_err() {
                    self.companion.message = "已移动桌宠，位置未保存。请检查设置文件的写入权限。".into();
                    self.say("桌宠位置未保存");
                }
            }
        }
        if down { ctx.request_repaint(); } else { self.companion.drag = None; }
        moved
    }

    fn pet_name_ui(&mut self, ui: &mut egui::Ui) {
        let edit_id = ui.make_persistent_id("pet-name");
        let Some(draft) = self.companion.name_draft.as_mut() else {
            ui.horizontal(|ui| {
                let name = egui::RichText::new(&self.settings.pet_name).size(18.0).strong();
                let width = (ui.available_width() - 56.0).max(1.0);
                let galley = egui::WidgetText::from(name).into_galley(ui, Some(egui::TextWrapMode::Truncate), width, egui::TextStyle::Body);
                ui.label(galley).on_hover_text(&self.settings.pet_name);
                if ui.button("改名").clicked() {
                    use egui::text::{CCursor, CCursorRange};
                    self.companion.name_draft = Some(self.settings.pet_name.clone());
                    self.companion.message.clear();
                    let mut state = egui::text_edit::TextEditState::default();
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(self.settings.pet_name.chars().count()))));
                    state.store(ui.ctx(), edit_id);
                    ui.memory_mut(|m| m.request_focus(edit_id));
                    ui.ctx().request_repaint();
                }
            });
            return;
        };
        let (save, cancel) = ui.horizontal(|ui| {
            let width = (ui.available_width() - 100.0).clamp(40.0, 220.0);
            let edit = ui.add(egui::TextEdit::singleline(draft).id(edit_id).desired_width(width)
                .char_limit(model::PET_NAME_LIMIT).hint_text(model::DEFAULT_PET_NAME));
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let escape = (edit.has_focus() || edit.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Escape));
            (ui.button("保存").clicked() || enter, ui.button("取消").clicked() || escape)
        }).inner;
        settings_hint(ui, "最多 24 个字符，留空恢复「小浮」。");
        if save {
            let name = model::normalized_pet_name(draft);
            if name != self.settings.pet_name {
                let previous = std::mem::replace(&mut self.settings.pet_name, name);
                if self.settings.try_save().is_err() {
                    self.settings.pet_name = previous;
                    self.companion.message = "昵称未保存，请检查设置文件的写入权限后重试。".into();
                    return;
                }
            }
        }
        if save || cancel {
            self.companion.name_draft = None;
            self.companion.message.clear();
        }
    }

    pub(crate) fn pet_settings(&mut self, ui: &mut egui::Ui) {
        settings_label(ui, "形象");
        settings_card(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(72.0), egui::Sense::hover());
                self.draw_large_pet(ui, rect.shrink(3.0));
                ui.vertical(|ui| {
                    self.pet_name_ui(ui);
                    ui.label(status(self.pet.state));
                });
            });
            ui.separator();
            let has_custom = self.companion.texture(ui.ctx(), Avatar::Custom).is_some();
            let importing = self.companion.importing.is_some();
            ui.add_enabled_ui(!importing, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for avatar in [Avatar::Classic, Avatar::Panda, Avatar::Custom] {
                        if avatar == Avatar::Custom && !has_custom { continue; }
                        if ui.selectable_label(self.settings.pet_avatar == avatar, avatar.label()).clicked() {
                            self.companion.message = match self.select_pet_avatar(avatar) {
                                Ok(()) => String::new(),
                                Err(_) => "无法保存形象设置，请检查数据目录的写入权限".into(),
                            };
                        }
                    }
                    if ui.button(if importing { "导入中…" } else { "选择图片…" }).clicked() {
                        self.pending.push(Cmd::ChoosePetImage);
                    }
                });
            });
            settings_hint(ui, "PNG、JPEG 或 WebP，最大 12 MB、4096 × 4096。导入为静态形象，透明背景会保留。");
            if !self.companion.message.is_empty() { ui.label(&self.companion.message); }
            if self.settings.pet_avatar == Avatar::Custom && !has_custom {
                ui.label("自定义图片不可用，暂时显示岛仔。请重新选择图片。");
            }
        });
        settings_label(ui, "显示与互动");
        settings_card(ui, |ui| {
            let previous = self.settings.desktop_pet;
            setting_row(ui, "桌面显示", "拖动调整位置，单击互动，右键更换形象。点击脚下的状态可打开专注。", &mut self.settings.desktop_pet);
            if previous != self.settings.desktop_pet {
                self.companion.message = match self.settings.try_save() {
                    Ok(()) => String::new(),
                    Err(_) => {
                        self.settings.desktop_pet = previous;
                        "无法保存桌面显示设置，请检查数据目录的写入权限".into()
                    }
                };
            }
            ui.separator();
            let mut pet = self.settings.pet;
            setting_row(ui, "岛上显示", "在顶部岛体收起时显示。开启后退出极简刘海。", &mut pet);
            if pet != self.settings.pet {
                self.companion.message = match self.try_set_pet(pet) {
                    Ok(()) => String::new(),
                    Err(_) => "无法保存岛上显示设置，请检查数据目录的写入权限".into(),
                };
            }
        });
    }

    pub fn desktop_pet_ui(&mut self, ctx: &egui::Context) {
        self.poll_portrait(ctx);
        if !self.settings.desktop_pet || self.fullscreen_hidden {
            self.companion.opened = false;
            self.companion.drag = None;
            return;
        }
        let opening = !self.companion.opened;
        self.companion.opened = true;
        let id = egui::ViewportId::from_hash_of("floating-island-pet");
        let window = egui::ViewportBuilder::default().with_title("浮岛桌宠").with_inner_size(WINDOW_SIZE)
            .with_decorations(false).with_transparent(true).with_resizable(false).with_active(false)
            .with_taskbar(false).with_always_on_top().with_visible(false);
        ctx.show_viewport_immediate(id, window, |ctx, _| {
            if opening {
                if let Some(origin) = crate::settings_window::pet_origin(self.settings.pet_position, WINDOW_SIZE, ctx) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(origin));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                self.settings.desktop_pet = false;
                if self.settings.try_save().is_err() {
                    self.companion.message = "桌宠已关闭，设置未保存。下次启动时可能再次显示。".into();
                    self.say("桌宠已关闭，设置未保存");
                }
                return;
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                let center = ui.max_rect().center_top() + egui::vec2(0.0, 47.0);
                let rect = Rect::from_center_size(center, Vec2::splat(84.0));
                self.draw_large_pet(ui, rect);
                let response = ui.interact(rect, ui.id().with("pet-portrait"), egui::Sense::click_and_drag());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "桌宠互动"));
                let dragged = self.move_desktop_pet(ctx, &response);
                if response.secondary_clicked() {
                    self.open_pet_settings();
                } else if response.clicked() && !dragged {
                    self.pet.react(PetState::Happy);
                }
                response.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(&self.settings.pet_name);
                let badge = Rect::from_center_size(center + egui::vec2(0.0, 56.0), egui::vec2(94.0, 26.0));
                ui.painter().rect_filled(badge, 13.0, Color32::from_rgb(38, 43, 51));
                let badge_response = ui.interact(badge, ui.id().with("pet-focus"), egui::Sense::click());
                let label = if badge_response.hovered() { "打开专注" } else { status(self.pet_state()) };
                ui.painter().text(badge.center(), egui::Align2::CENTER_CENTER, label, crate::theme::settings_font(12.0), Color32::WHITE);
                badge_response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "打开专注"));
                if badge_response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.show_page(crate::app::FOCUS_PAGE);
                }
            });
            ctx.request_repaint_after(Duration::from_millis(if crate::bar_layout::animations_enabled() { 90 } else { 500 }));
        });
    }
}
