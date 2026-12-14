#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod otp;
mod scan;
mod screen_capture;
mod store;
mod system_theme;
mod file_dialog;

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, FontId, Frame, ImageData, Margin, RichText, Rounding, Stroke, TextureHandle, TextureOptions, Ui, Vec2};
use otp::{OtpEntry, OtpKind};
use screen_capture::DesktopCapture;
use store::LoadReport;

/// 主窗口标题，同时用于 Win32 FindWindowW 定位自身窗口。
const WINDOW_TITLE: &str = "AuthKey — 2FA 验证码管理器";

// ---------- 主题：跟随 Windows 系统浅色 / 深色 ----------
mod theme {
    use super::*;

    #[derive(Clone, Copy)]
    pub struct Theme {
        pub bg: Color32,
        pub panel: Color32,
        pub card: Color32,
        pub card_hover: Color32,
        pub border: Color32,
        pub text: Color32,
        pub muted: Color32,
        pub accent: Color32,
        pub green: Color32,
        pub amber: Color32,
        pub red: Color32,
        pub dark: bool,
    }

    /// 深色 / 浅色两套配色。浅色使用接近 Windows 11 的 Fluent 观感。
    pub fn palette(dark: bool) -> Theme {
        if dark {
            Theme {
                bg: Color32::from_rgb(15, 18, 30),
                panel: Color32::from_rgb(24, 28, 44),
                card: Color32::from_rgb(32, 37, 56),
                card_hover: Color32::from_rgb(40, 46, 68),
                border: Color32::from_rgb(55, 62, 86),
                text: Color32::from_rgb(232, 236, 248),
                muted: Color32::from_rgb(148, 156, 180),
                accent: Color32::from_rgb(99, 132, 255),
                green: Color32::from_rgb(52, 199, 123),
                amber: Color32::from_rgb(245, 178, 66),
                red: Color32::from_rgb(240, 92, 92),
                dark: true,
            }
        } else {
            Theme {
                bg: Color32::from_rgb(243, 244, 248),
                panel: Color32::from_rgb(255, 255, 255),
                card: Color32::from_rgb(255, 255, 255),
                card_hover: Color32::from_rgb(240, 244, 252),
                border: Color32::from_rgb(214, 219, 230),
                text: Color32::from_rgb(27, 31, 42),
                muted: Color32::from_rgb(105, 113, 132),
                accent: Color32::from_rgb(59, 102, 232),
                green: Color32::from_rgb(16, 145, 82),
                amber: Color32::from_rgb(178, 110, 12),
                red: Color32::from_rgb(205, 48, 48),
                dark: false,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Issuer,
    Account,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    All,
    Grouped,
}

#[derive(Debug, Clone)]
enum Toast {
    Info(String, Instant),
    Error(String, Instant),
}

impl Toast {
    fn message(&self) -> &str {
        match self {
            Self::Info(m, _) | Self::Error(m, _) => m,
        }
    }
    fn expired(&self) -> bool {
        match self {
            Self::Info(_, t) | Self::Error(_, t) => t.elapsed() > Duration::from_secs(3),
        }
    }
    fn color(&self, t: theme::Theme) -> Color32 {
        match self {
            Self::Info(..) => t.green,
            Self::Error(..) => t.red,
        }
    }
}

type FetchResult = Result<Vec<String>, String>;

enum AsyncEvent {
    ImageQr(FetchResult),
    ScreenCapture(Result<DesktopCapture, String>),
    ThemeChanged(bool),
}

struct QrDialog {
    open: bool,
    rows: Option<Vec<Vec<bool>>>,
    issuer: String,
    account: String,
    just_opened: bool,
}

impl Default for QrDialog {
    fn default() -> Self {
        Self {
            open: false,
            rows: None,
            issuer: String::new(),
            account: String::new(),
            just_opened: false,
        }
    }
}

#[derive(Debug, Default)]
struct ImportDialog {
    open: bool,
    text: String,
    /// 刚打开的那一帧不响应「点击外部」，否则会与打开它的那次点击冲突。
    just_opened: bool,
}

/// 屏幕框选状态：冻结画面绘制在独立的全屏覆盖窗口里。
struct CaptureOverlay {
    active: bool,
    capture: Option<DesktopCapture>,
    texture: Option<TextureHandle>,
    drag_start: Option<egui::Pos2>,
    drag_current: egui::Pos2,
    /// 冻结画面在覆盖窗口内的绘制矩形（用于坐标换算）。
    img_rect: egui::Rect,
    /// 图像像素 -> 窗口逻辑坐标的缩放比。
    fit_scale: f32,
    /// 本次框选要显示的显示器区域（屏幕坐标）。
    screen_rect: egui::Rect,
}

impl Default for CaptureOverlay {
    fn default() -> Self {
        Self {
            active: false,
            capture: None,
            texture: None,
            drag_start: None,
            drag_current: egui::Pos2::ZERO,
            img_rect: egui::Rect::NOTHING,
            fit_scale: 1.0,
            screen_rect: egui::Rect::NOTHING,
        }
    }
}

/// 按字符数截断，超出加省略号。
fn truncate_chars(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

struct App {
    report: LoadReport,
    last_modified: Option<std::time::SystemTime>,
    search: String,
    issuer_filter: String,
    sort: SortMode,
    view: ViewMode,
    copied: Option<(String, Instant)>,
    toast: Option<Toast>,
    qr: QrDialog,
    import: ImportDialog,
    rx: Receiver<AsyncEvent>,
    tx: Sender<AsyncEvent>,
    confirm_delete: Option<(String, String)>, // (url, 账号显示名)
    last_frame: Instant,
    dark_mode: bool,
    overlay: CaptureOverlay,
    /// 截图期间被挪出屏幕的窗口原位置。
    saved_window_pos: Option<(i32, i32)>,
}

impl App {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let report = store::load();
        let last_modified = store::modified_time();
        Self {
            report,
            last_modified,
            search: String::new(),
            issuer_filter: String::new(),
            sort: SortMode::Issuer,
            view: ViewMode::All,
            copied: None,
            toast: None,
            qr: QrDialog::default(),
            import: ImportDialog::default(),
            rx,
            tx,
            confirm_delete: None,
            last_frame: Instant::now(),
            dark_mode: system_theme::is_dark(),
            overlay: CaptureOverlay::default(),
            saved_window_pos: None,
        }
    }

    fn notify_info(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast::Info(msg.into(), Instant::now()));
    }

    /// 识别到的链接直接写入 authenticator.txt（扫码 / 图片识别的统一出口）。
    fn auto_import_links(&mut self, links: Vec<String>) {
        // 扫码是从「导入」弹窗里发起时，成功后一并关掉弹窗
        self.import.open = false;
        self.import.text.clear();
        match store::add_links(&links) {
            Ok(0) => {
                let n = links.len();
                if n == 1 {
                    self.notify_info("该账号已存在，未重复添加");
                } else {
                    self.notify_info(format!("识别到 {n} 个二维码，均已存在"));
                }
            }
            Ok(n) => {
                self.reload();
                self.notify_info(format!("已自动添加 {n} 条 2FA 记录"));
            }
            Err(e) => self.notify_error(e),
        }
    }

    fn notify_error(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast::Error(msg.into(), Instant::now()));
    }

    fn reload(&mut self) {
        self.report = store::load();
        self.last_modified = store::modified_time();
    }

    /// 外部文件变更检测：每 1 秒比较修改时间。
    fn maybe_reload(&mut self) {
        if self.last_frame.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_frame = Instant::now();
        let current = store::modified_time();
        if current != self.last_modified {
            self.reload();
        }
    }

    fn copy_code(&mut self, code: String) {
        match arboard::Clipboard::new() {
            Ok(mut cb) => {
                if cb.set_text(&code).is_ok() {
                    self.copied = Some((code, Instant::now()));
                    self.notify_info("验证码已复制到剪贴板");
                } else {
                    self.notify_error("复制失败：剪贴板不可用");
                }
            }
            Err(_) => self.notify_error("复制失败：剪贴板不可用"),
        }
    }

    fn add_links(&mut self, links: Vec<String>) {
        if links.is_empty() {
            self.notify_error("没有可导入的链接");
            return;
        }
        let existing: HashSet<String> = self.report.entries.iter().map(|e| e.raw_url.clone()).collect();
        let mut added = 0;
        let mut errors = Vec::new();
        for link in links {
            let link = link.trim().to_string();
            if link.is_empty() || existing.contains(&link) {
                continue;
            }
            match OtpEntry::from_url(&link) {
                Ok(e) => {
                    self.report.entries.push(e);
                    added += 1;
                }
                Err(err) => {
                    errors.push(format!("忽略无效链接：{err}"));
                }
            }
        }
        if let Some(err) = errors.first() {
            self.notify_error(err.clone());
        }
        if added > 0 {
            let urls: Vec<_> = self.report.entries.iter().map(|e| e.raw_url.clone()).collect();
            match store::save_from_urls(&urls) {
                Ok(()) => {
                    self.reload();
                    self.notify_info(format!("已添加 {added} 条记录"));
                }
                Err(e) => self.notify_error(format!("写入文件失败：{e}")),
            }
        } else {
            self.notify_info("没有新记录（已存在或无效）");
        }
    }

    fn delete_entry(&mut self, url: String, name: String) {
        let urls: Vec<_> = self
            .report
            .entries
            .iter()
            .filter(|e| e.raw_url != url)
            .map(|e| e.raw_url.clone())
            .collect();
        match store::save_from_urls(&urls) {
            Ok(()) => {
                self.reload();
                self.notify_info(format!("已删除 {name}"));
            }
            Err(e) => self.notify_error(format!("删除失败：{e}")),
        }
        self.confirm_delete = None;
    }

    /// 过滤 + 排序后的可见条目（扁平）。
    fn visible_entries(&self) -> Vec<OtpEntry> {
        let q = self.search.trim().to_ascii_lowercase();
        let f = self.issuer_filter.trim().to_ascii_lowercase();
        let mut items: Vec<_> = self
            .report
            .entries
            .iter()
            .filter(|e| {
                let match_q = q.is_empty()
                    || e.account.to_ascii_lowercase().contains(&q)
                    || e.issuer.to_ascii_lowercase().contains(&q);
                let match_f = f.is_empty() || e.issuer.to_ascii_lowercase() == f;
                match_q && match_f
            })
            .cloned()
            .collect();
        match self.sort {
            SortMode::Issuer => items.sort_by(|a, b| {
                a.issuer
                    .to_ascii_lowercase()
                    .cmp(&b.issuer.to_ascii_lowercase())
                    .then_with(|| a.account.to_ascii_lowercase().cmp(&b.account.to_ascii_lowercase()))
            }),
            SortMode::Account => items.sort_by(|a, b| {
                a.account
                    .to_ascii_lowercase()
                    .cmp(&b.account.to_ascii_lowercase())
                    .then_with(|| a.issuer.to_ascii_lowercase().cmp(&b.issuer.to_ascii_lowercase()))
            }),
        }
        items
    }

    fn install_style(ctx: &egui::Context, t: theme::Theme) {
        let mut style = (*ctx.style()).clone();
        // egui 0.28: must rebuild visuals from the correct preset; setting only
        // dark_mode flips the flag without recoloring widget backgrounds.
        style.visuals = if t.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        style.visuals.widgets.noninteractive.bg_fill = t.panel;
        style.visuals.widgets.noninteractive.fg_stroke.color = t.text;
        style.visuals.widgets.inactive.bg_fill = t.card;
        style.visuals.widgets.inactive.fg_stroke.color = t.text;
        style.visuals.widgets.hovered.bg_fill = t.card_hover;
        style.visuals.widgets.hovered.fg_stroke.color = t.text;
        style.visuals.widgets.active.bg_fill = t.accent;
        style.visuals.widgets.active.fg_stroke.color = Color32::WHITE;
        style.visuals.selection.bg_fill = t.accent;
        style.visuals.extreme_bg_color = t.bg;
        style.visuals.window_fill = t.panel;
        style.visuals.panel_fill = t.bg;
        style.visuals.window_stroke = Stroke::new(1.0_f32, t.border);
        // 用主题色覆盖深色预设的默认控件配色
        style.visuals.widgets.noninteractive.bg_stroke.color = t.border;
        style.visuals.widgets.inactive.bg_stroke.color = t.border;
        style.visuals.widgets.hovered.bg_stroke.color = t.accent;
        style.visuals.widgets.active.bg_stroke.color = t.accent;
        style.visuals.widgets.noninteractive.rounding = Rounding::same(8.0);
        style.visuals.widgets.inactive.rounding = Rounding::same(8.0);
        style.visuals.widgets.hovered.rounding = Rounding::same(8.0);
        style.visuals.widgets.active.rounding = Rounding::same(8.0);
        style.spacing.button_padding = Vec2::new(10.0, 6.0);
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        ctx.set_style(style);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.maybe_reload();
        let mut t = theme::palette(self.dark_mode);
        Self::install_style(ctx, t);

        // 处理异步扫码结果
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AsyncEvent::ThemeChanged(dark) => {
                    self.dark_mode = dark;
                    t = theme::palette(dark);
                    Self::install_style(ctx, t);
                }
                AsyncEvent::ScreenCapture(result) => {
                    match result {
                        Ok(cap) => {
                            // 把冻结画面上传为纹理
                            let rgba = cap.image.as_raw().as_slice();
                            let mut pixels = Vec::with_capacity(rgba.len() / 4);
                            for px in rgba.chunks_exact(4) {
                                pixels.push(Color32::from_rgba_premultiplied(px[0], px[1], px[2], px[3]));
                            }
                            let ci = eframe::egui::ColorImage {
                                size: [cap.image.width() as usize, cap.image.height() as usize],
                                pixels,
                            };
                            self.overlay.texture = Some(ctx.load_texture(
                                "screen-frozen",
                                ImageData::Color(ci.into()),
                                TextureOptions::LINEAR,
                            ));
                            // 覆盖窗口与该显示器逐像素对齐（物理像素 -> 逻辑点）
                            let ppp = ctx.pixels_per_point();
                            self.overlay.screen_rect = egui::Rect::from_min_size(
                                egui::pos2(cap.origin_x as f32 / ppp, cap.origin_y as f32 / ppp),
                                egui::vec2(
                                    cap.image.width() as f32 / ppp,
                                    cap.image.height() as f32 / ppp,
                                ),
                            );
                            self.overlay.capture = Some(cap);
                            self.overlay.active = true;
                            self.overlay.drag_start = None;
                        }
                        Err(e) => {
                            // 截屏失败也要把窗口挪回来
                            self.close_overlay();
                            self.notify_error(e);
                        }
                    }
                }
                AsyncEvent::ImageQr(Ok(texts)) => {
                    let links: Vec<String> = texts
                        .iter()
                        .flat_map(|t| t.lines())
                        .map(str::trim)
                        .filter(|l| l.to_ascii_lowercase().starts_with("otpauth://"))
                        .map(str::to_string)
                        .collect();
                    if links.is_empty() {
                        if texts.is_empty() {
                            self.notify_error("未识别到二维码，请换一张更清晰的图片");
                        } else {
                            self.notify_error("识别到二维码，但不是 2FA 链接");
                        }
                    } else {
                        // 识别到即自动写入本地文件，无需二次确认
                        self.auto_import_links(links);
                    }
                }
                AsyncEvent::ImageQr(Err(e)) => self.notify_error(e),
            }
        }

        // 顶部工具栏
        egui::TopBottomPanel::top("toolbar")
            .exact_height(88.0)
            .frame(Frame::none().fill(t.panel))
            .show(ctx, |ui| self.toolbar(ui, t));

        // 底部状态栏
        egui::TopBottomPanel::bottom("statusbar")
            .exact_height(30.0)
            .frame(Frame::none().fill(t.panel))
            .show(ctx, |ui| self.statusbar(ui, t));

        // 主列表
        egui::CentralPanel::default()
            .frame(Frame::none().fill(t.bg).inner_margin(Margin::same(16.0)))
            .show(ctx, |ui| self.content(ui, t));

        // 截图框选遮罩（最高层）
        self.render_capture_overlay(ctx);

        // 弹窗
        self.render_import_dialog(ctx, t);
        self.render_qr_dialog(ctx, t);
        self.render_delete_confirm(ctx, t);
        self.render_toast(ctx, t);

        // 每秒重绘刷新倒计时；复制提示消失时也要重绘
        if self.copied.as_ref().is_some_and(|(_, t)| t.elapsed() < Duration::from_secs(2))
            || self.toast.as_ref().is_some_and(|t| !t.expired())
        {
            ctx.request_repaint_after(Duration::from_millis(200));
        } else if self.report.entries.iter().any(|e| e.kind == OtpKind::Totp) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

impl App {
    fn toolbar(&mut self, ui: &mut Ui, t: theme::Theme) {
        let btn_h = 38.0;
        // 窄窗口下只显示图标，避免按钮被裁切
        let wide = ui.available_width() >= 1240.0;
        let compact = !wide;
        ui.horizontal_centered(|ui| {
            ui.add_space(12.0);
            if wide {
                ui.label(RichText::new("🔐 AuthKey").font(FontId::proportional(22.0)).color(t.text).strong());
                ui.add_space(14.0);
            } else {
                ui.label(RichText::new("🔐").font(FontId::proportional(22.0)).color(t.text));
                ui.add_space(8.0);
            }

            // 搜索
            let search_w = if wide { 210.0 } else { 160.0 };
            let search_resp = ui.add_sized(
                Vec2::new(search_w, btn_h),
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text(if wide { "🔍 搜索账号 / 发行方…" } else { "🔍 搜索…" })
                    .font(FontId::proportional(15.0))
                    .vertical_align(egui::Align::Center),
            );
            if !self.search.is_empty() {
                if ui
                    .add_sized(Vec2::new(30.0, btn_h), egui::Button::new(RichText::new("✕").size(15.0)))
                    .clicked()
                {
                    self.search.clear();
                }
            }
            let _ = search_resp;

            ui.add_space(8.0);
            let issuers = self.issuer_list();
            let current = if self.issuer_filter.is_empty() {
                "全部发行方".to_string()
            } else {
                self.issuer_filter.clone()
            };
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = btn_h;
                egui::ComboBox::from_id_source("issuer_filter")
                    .selected_text(RichText::new(current).size(15.0))
                    .width(if wide { 130.0 } else { 104.0 })
                    .show_ui(ui, |ui| {
                        for iss in issuers {
                            let label = if iss.is_empty() { "全部".to_string() } else { iss.clone() };
                            ui.selectable_value(&mut self.issuer_filter, iss.clone(), label);
                        }
                    });
            });

            ui.add_space(10.0);
            // 分组 / 排序
            let grouped = self.view == ViewMode::Grouped;
            let group_txt = if compact { "📁" } else { "📁 分组" };
            if ui
                .add_sized(
                    Vec2::new(if compact { 46.0 } else { 96.0 }, btn_h),
                    egui::SelectableLabel::new(grouped, RichText::new(group_txt).size(15.0)),
                )
                .on_hover_text("按发行方分组显示")
                .clicked()
            {
                self.view = if grouped { ViewMode::Grouped } else { ViewMode::All };
            }
            let by_account = self.sort == SortMode::Account;
            let sort_txt = if compact { "↕" } else { "↕ 账号排序" };
            if ui
                .add_sized(
                    Vec2::new(if compact { 46.0 } else { 112.0 }, btn_h),
                    egui::SelectableLabel::new(by_account, RichText::new(sort_txt).size(15.0)),
                )
                .on_hover_text(if by_account { "当前：按账号排序" } else { "当前：按发行方排序" })
                .clicked()
            {
                self.sort = if by_account { SortMode::Account } else { SortMode::Issuer };
            }

            ui.add_space(12.0);
            let (w_import, w_scan, w_img, w_refresh) = if compact {
                (46.0, 46.0, 46.0, 46.0)
            } else {
                (104.0, 118.0, 104.0, 96.0)
            };
            if ui
                .add_sized(
                    Vec2::new(w_import, btn_h),
                    egui::Button::new(RichText::new(if compact { "＋" } else { "＋ 导入" }).size(15.0)),
                )
                .on_hover_text("手动粘贴 otpauth 链接导入")
                .clicked()
            {
                self.import.open = true;
                self.import.just_opened = true;
            }
            if ui
                .add_sized(
                    Vec2::new(w_scan, btn_h),
                    egui::Button::new(RichText::new(if compact { "📷" } else { "📷 扫屏幕" }).size(15.0)),
                )
                .on_hover_text("隐藏本窗口后框选屏幕二维码（支持多屏）")
                .clicked()
            {
                self.start_screen_capture(ui.ctx());
            }
            if ui
                .add_sized(
                    Vec2::new(w_img, btn_h),
                    egui::Button::new(RichText::new(if compact { "🖼" } else { "🖼 图片" }).size(15.0)),
                )
                .on_hover_text("从本地图片文件识别二维码")
                .clicked()
            {
                self.pick_image_and_decode(ui.ctx());
            }
            if ui
                .add_sized(
                    Vec2::new(w_refresh, btn_h),
                    egui::Button::new(RichText::new(if compact { "🔄" } else { "🔄 刷新" }).size(15.0)),
                )
                .on_hover_text("从文件重新加载")
                .clicked()
            {
                self.reload();
                self.notify_info("已从文件重新加载");
            }
        });
    }

    fn issuer_list(&self) -> Vec<String> {
        let mut set: Vec<String> = self.report.entries.iter().map(|e| e.issuer.clone()).collect();
        set.sort();
        set.dedup();
        set.insert(0, String::new()); // 全部
        set
    }

    fn statusbar(&mut self, ui: &mut Ui, t: theme::Theme) {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(RichText::new(format!("共 {} 条", self.report.entries.len())).color(t.muted).size(12.0));
            ui.separator();
            // 无法解析的行给出明确提示，而不是静默丢弃
            if !self.report.bad_lines.is_empty() {
                let n = self.report.bad_lines.len();
                let first = &self.report.bad_lines[0];
                ui.label(
                    RichText::new(format!("⚠ {n} 行无法解析（第 {} 行）", first.0))
                        .color(t.amber)
                        .size(12.0),
                )
                .on_hover_text(format!("第 {} 行：{}\n{}", first.0, first.1, first.2));
                ui.separator();
            }
            let path = store::data_path();
            let exists = path.exists();
            ui.label(
                RichText::new(path.to_string_lossy().into_owned())
                    .color(if exists { t.muted } else { t.amber })
                    .size(11.0),
            )
            .on_hover_text(if exists { "数据文件位置" } else { "文件不存在，导入后会自动创建" });
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                if let Some((_, copied_at)) = &self.copied {
                    if copied_at.elapsed() < Duration::from_secs(2) {
                        ui.label(RichText::new("✓ 已复制").color(t.green).size(12.0));
                    }
                }
                ui.label(RichText::new("AuthKey v1.0").color(t.muted).size(11.0));
            });
        });
    }

    fn content(&mut self, ui: &mut Ui, t: theme::Theme) {
        let items = self.visible_entries();
        if items.is_empty() {
            self.empty_state(ui, t);
            return;
        }

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| match self.view {
                ViewMode::All => {
                    ui.vertical(|ui| {
                        for e in &items {
                            self.entry_card(ui, e, t);
                        }
                    });
                }
                ViewMode::Grouped => {
                    let mut groups: Vec<(String, Vec<&OtpEntry>)> = Vec::new();
                    for e in &items {
                        if let Some(g) = groups.iter_mut().find(|(k, _)| k == &e.issuer) {
                            g.1.push(e);
                        } else {
                            groups.push((e.issuer.clone(), vec![e]));
                        }
                    }
                    for (issuer, entries) in groups {
                        ui.label(
                            RichText::new(format!("📁 {issuer}  ({})", entries.len()))
                                .color(t.accent)
                                .size(15.0)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        for e in entries {
                            self.entry_card(ui, e, t);
                        }
                        ui.add_space(10.0);
                    }
                }
            });
    }

    fn empty_state(&mut self, ui: &mut Ui, t: theme::Theme) {
        ui.vertical_centered(|ui| {
            ui.add_space(80.0);
            ui.label(RichText::new("🔐").size(64.0));
            ui.add_space(12.0);
            if self.report.entries.is_empty() {
                ui.label(RichText::new("还没有任何 2FA 账号").font(FontId::proportional(20.0)).color(t.text).strong());
                ui.add_space(8.0);
                if self.report.file_exists {
                    ui.label(RichText::new("数据文件已存在，但没有可用的 otpauth:// 记录").color(t.amber).size(13.0));
                    ui.add_space(4.0);
                }
                ui.label(RichText::new(format!("将 otpauth:// 链接写入 {}，或点击顶部「导入」", store::data_path().display())).color(t.muted).size(13.0));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let total = ui.available_width();
                    ui.add_space((total - 300.0).max(0.0) / 2.0);
                    if ui
                        .add_sized(Vec2::new(140.0, 40.0), egui::Button::new(RichText::new("📷 扫描屏幕").size(15.0)))
                        .clicked()
                    {
                        self.start_screen_capture(ui.ctx());
                    }
                    if ui
                        .add_sized(Vec2::new(140.0, 40.0), egui::Button::new(RichText::new("＋ 手动导入").size(15.0)))
                        .clicked()
                    {
                        self.import.open = true;
                        self.import.just_opened = true;
                    }
                });
            } else {
                ui.label(RichText::new("没有匹配的账号").font(FontId::proportional(20.0)).color(t.text).strong());
                ui.add_space(8.0);
                if ui.button("清除筛选").clicked() {
                    self.search.clear();
                    self.issuer_filter.clear();
                }
            }
        });
    }

    fn entry_card(&mut self, ui: &mut Ui, e: &OtpEntry, t: theme::Theme) {
        let code = e.code();
        let remaining = e.remaining();
        let progress = 1.0 - e.elapsed_fraction();
        let id = egui::Id::new(format!("card_{}", e.raw_url));

        ui.push_id(id, |ui| {
            let h = 76.0;
            let (rect, response) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), h),
                egui::Sense::click(),
            );
            let painter = ui.painter_at(rect);
            let hovered = response.hovered();
            painter.rect_filled(rect, Rounding::same(12.0), if hovered { t.card_hover } else { t.card });
            painter.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, t.border));

            let cy = rect.center().y;

            // 1) 发行方图标
            let icon_size = 44.0;
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.min.x + 16.0 + icon_size / 2.0, cy),
                Vec2::splat(icon_size),
            );
            painter.rect_filled(icon_rect, Rounding::same(11.0), t.accent);
            let initial = e.issuer.chars().next().unwrap_or('?').to_ascii_uppercase();
            painter.text(icon_rect.center(), egui::Align2::CENTER_CENTER, initial.to_string(), FontId::proportional(22.0), Color32::WHITE);

            // 2) 发行方 + 账号（同一行并排）
            let mut x = icon_rect.max.x + 12.0;
            let issuer_txt = truncate_chars(&e.issuer, 18);
            let galley = painter.layout_no_wrap(issuer_txt, FontId::proportional(16.0), t.text);
            let iw = galley.size().x;
            painter.galley(egui::pos2(x, cy - galley.size().y / 2.0), galley, t.text);
            x += iw + 10.0;
            let acct = if e.account.is_empty() { "—".to_string() } else { truncate_chars(&e.account, 24) };
            let galley2 = painter.layout_no_wrap(acct, FontId::proportional(14.0), t.muted);
            painter.galley(egui::pos2(x, cy - galley2.size().y / 2.0), galley2, t.muted);

            // 3) 右侧按钮区（先算出来，给中间内容留空间）
            let bw = 64.0_f32;
            let bh = 36.0_f32;
            let gap = 8.0_f32;
            let right_pad = 16.0_f32;
            let qr_rect = egui::Rect::from_center_size(
                egui::pos2(rect.max.x - right_pad - bw / 2.0, cy),
                Vec2::new(bw, bh),
            );
            let copy_rect = egui::Rect::from_center_size(
                egui::pos2(qr_rect.min.x - gap - bw / 2.0, cy),
                Vec2::new(bw, bh),
            );
            let mid_right = copy_rect.min.x - 18.0;

            // 4) 验证码 + 进度条 + 秒数（同一行，靠右区）
            let code_color = if e.kind == OtpKind::Totp && remaining <= 5 { t.red } else { t.green };
            let sec_w = 34.0_f32;
            let bar_w = 76.0_f32;
            let bar_gap = 10.0_f32;
            let code_galley = painter.layout_no_wrap(code.clone(), FontId::monospace(28.0), code_color);
            let code_w = code_galley.size().x;
            let block_w = code_w + bar_gap + bar_w + bar_gap + sec_w;
            let block_x = (mid_right - block_w).max(x + 12.0);
            painter.galley(egui::pos2(block_x, cy - code_galley.size().y / 2.0), code_galley, code_color);

            if e.kind == OtpKind::Totp {
                let bar_rect = egui::Rect::from_center_size(
                    egui::pos2(block_x + code_w + bar_gap + bar_w / 2.0, cy),
                    Vec2::new(bar_w, 7.0),
                );
                painter.rect_filled(bar_rect, Rounding::same(4.0), t.border);
                let fill_w = bar_rect.width() * progress.clamp(0.0, 1.0);
                if fill_w > 0.0 {
                    let fill_rect = egui::Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, bar_rect.height()));
                    painter.rect_filled(fill_rect, Rounding::same(4.0), if remaining <= 5 { t.red } else { t.accent });
                }
                painter.text(
                    egui::pos2(bar_rect.max.x + bar_gap, cy),
                    egui::Align2::LEFT_CENTER,
                    format!("{remaining}s"),
                    FontId::proportional(14.0),
                    if remaining <= 5 { t.red } else { t.muted },
                );
            } else {
                painter.text(
                    egui::pos2(block_x + code_w + bar_gap, cy),
                    egui::Align2::LEFT_CENTER,
                    "HOTP",
                    FontId::proportional(13.0),
                    t.amber,
                );
            }

            // 5) 复制按钮
            let btn_response = ui.interact(copy_rect, id.with("copy"), egui::Sense::click());
            let btn_hover = btn_response.hovered();
            painter.rect_filled(copy_rect, Rounding::same(9.0), if btn_hover { t.green } else { t.accent });
            painter.text(copy_rect.center(), egui::Align2::CENTER_CENTER, "复制", FontId::proportional(14.0), Color32::WHITE);
            if btn_response.clicked() {
                let c = code.clone();
                self.copy_code(c);
            }
            btn_response.on_hover_text("复制验证码");

            // 6) 二维码按钮
            let qr_response = ui.interact(qr_rect, id.with("qr"), egui::Sense::click());
            let qr_hover = qr_response.hovered();
            painter.rect_filled(qr_rect, Rounding::same(9.0), if qr_hover { t.card_hover } else { t.border });
            painter.text(qr_rect.center(), egui::Align2::CENTER_CENTER, "二维码", FontId::proportional(13.0), t.text);
            if qr_response.clicked() {
                self.qr.rows = scan::qr_matrix(&e.raw_url);
                self.qr.issuer = e.issuer.clone();
                self.qr.account = e.account.clone();
                self.qr.open = true;
                self.qr.just_opened = true;
            }
            qr_response.on_hover_text("显示此账号的二维码");

            // 7) 右键菜单：删除该账号
            response.context_menu(|ui| {
                let name = if e.issuer.is_empty() {
                    e.account.clone()
                } else {
                    format!("{} · {}", e.issuer, e.account)
                };
                ui.label(RichText::new(name).color(t.muted).size(12.0));
                ui.separator();
                if ui.button("🗑 删除此账号").clicked() {
                    self.confirm_delete = Some((e.raw_url.clone(), e.account.clone()));
                    ui.close_menu();
                }
            });
        });
        ui.add_space(8.0);
    }

    /// 弹出图片选择对话框并在后台识别二维码。
    fn pick_image_and_decode(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx2 = ctx.clone();
        let hwnd = screen_capture::find_window(WINDOW_TITLE).unwrap_or(0);
        std::thread::spawn(move || {
            let Some(path) = file_dialog::pick_image(hwnd) else {
                return; // 用户取消
            };
            let result: FetchResult = scan::decode_image_file(&path)
                .map(|texts| texts)
                .map_err(|e| format!("{}: {e}", path.display()));
            let _ = tx.send(AsyncEvent::ImageQr(result));
            ctx2.request_repaint();
        });
    }

    /// 启动一次屏幕框选：把自身窗口挪到屏幕外 → 后台截屏 → 弹出全屏覆盖视口。
    fn start_screen_capture(&mut self, ctx: &egui::Context) {
        let ctx2 = ctx.clone();
        let tx = self.tx.clone();
        // 先判定窗口落在哪块屏（必须在挪走窗口之前）
        let index = screen_capture::monitor_index_for_window().unwrap_or(0);
        let hwnd = screen_capture::find_window(WINDOW_TITLE);
        // 记录原位置并把窗口移出可视区域：窗口不消失、事件循环不断，
        // 但不会出现在截图里（避免“一闪”）。
        self.saved_window_pos = hwnd.and_then(screen_capture::move_offscreen);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(220));
            let result = screen_capture::capture_monitor(index);
            let _ = tx.send(AsyncEvent::ScreenCapture(result));
            ctx2.request_repaint();
        });
    }

    fn render_import_dialog(&mut self, ctx: &egui::Context, t: theme::Theme) {
        if !self.import.open {
            return;
        }
        let mut open = self.import.open;
        let mut add_clicked = false;
        let mut capture = false;
        let mut cancel_clicked = false;
        let response = egui::Window::new("导入 2FA 链接")
            .open(&mut open)
            .resizable(true)
            .default_size(Vec2::new(560.0, 360.0))
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("粘贴 otpauth:// 链接后点「添加到文件」；扫码识别成功会直接写入文件。")
                        .color(t.muted)
                        .size(13.0),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::multiline(&mut self.import.text)
                        .hint_text("otpauth://totp/GitHub:user@example.com?secret=...&issuer=GitHub")
                        .desired_rows(10)
                        .font(FontId::monospace(12.0)),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("🖥 从屏幕识别").clicked() {
                        capture = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("取消").clicked() {
                            cancel_clicked = true;
                        }
                        if ui.button(RichText::new("添加到文件").strong()).clicked() {
                            add_clicked = true;
                        }
                    });
                });
            });

        // 打开后的第一帧跳过「点击外部」判定，避免与打开弹窗的那次点击冲突
        let guard = std::mem::replace(&mut self.import.just_opened, false);
        let clicked_outside = response
            .as_ref()
            .map(|r| r.response.clicked_elsewhere())
            .unwrap_or(false)
            && !guard;
        if cancel_clicked
            || clicked_outside
            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            open = false;
        }
        self.import.open = open;
        if capture {
            self.start_screen_capture(ctx);
        }
        if add_clicked {
            let links = store::normalize_links(&self.import.text);
            self.add_links(links);
            self.import.open = false;
            self.import.text.clear();
        }
    }

    fn render_qr_dialog(&mut self, ctx: &egui::Context, t: theme::Theme) {
        if !self.qr.open {
            return;
        }
        let mut open = self.qr.open;
        let response = egui::Window::new(format!("二维码 - {}", self.qr.issuer))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(&self.qr.account).color(t.muted).size(13.0));
                    ui.add_space(10.0);
                    if let Some(rows) = &self.qr.rows {
                        draw_qr(ui, rows, 320.0);
                    } else {
                        ui.label(RichText::new("二维码生成失败").color(t.red));
                    }
                    ui.add_space(10.0);
                    ui.label(RichText::new("用其他设备的验证器扫描此码即可添加").color(t.muted).size(12.0));
                });
            });
        let guard = std::mem::replace(&mut self.qr.just_opened, false);
        let clicked_outside = response
            .as_ref()
            .map(|r| r.response.clicked_elsewhere())
            .unwrap_or(false)
            && !guard;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || clicked_outside {
            open = false;
        }
        self.qr.open = open;
    }

    fn render_delete_confirm(&mut self, ctx: &egui::Context, t: theme::Theme) {
        // 预留：外部调用可设置确认框；当前在卡片上未放删除按钮，保留接口以便扩展
        if let Some((url, name)) = self.confirm_delete.clone() {
            let mut open = true;
            egui::Window::new("确认删除")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(format!("确定删除「{name}」吗？此操作会修改本地文件。"));
                    ui.horizontal(|ui| {
                        if ui.button("取消").clicked() {
                            self.confirm_delete = None;
                        }
                        if ui.button(RichText::new("删除").color(t.red)).clicked() {
                            self.delete_entry(url.clone(), name.clone());
                        }
                    });
                });
            if !open {
                self.confirm_delete = None;
            }
        }
    }

    fn render_toast(&mut self, ctx: &egui::Context, t: theme::Theme) {
        let Some(toast) = &self.toast else { return };
        if toast.expired() {
            self.toast = None;
            return;
        }
        let msg = toast.message().to_string();
        let color = toast.color(t);
        egui::TopBottomPanel::bottom("toast")
            .exact_height(44.0)
            .frame(Frame::none().fill(t.card).inner_margin(Margin::symmetric(16.0, 8.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("●").color(color).size(14.0));
                    ui.label(RichText::new(&msg).color(t.text).size(14.0));
                });
            });
    }

    /// 全屏冻结截图框选：在独立无边框视口里铺满目标显示器。
    /// 拖动选择区域，松开后识别二维码；Esc / 右键取消。
    fn render_capture_overlay(&mut self, ctx: &egui::Context) {
        if !self.overlay.active {
            return;
        }
        let screen_rect = self.overlay.screen_rect;
        let builder = egui::ViewportBuilder::default()
            .with_title("AuthKey 截图")
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(false)
            .with_position(screen_rect.min)
            .with_inner_size(screen_rect.size())
            .with_window_level(egui::WindowLevel::AlwaysOnTop)
            .with_always_on_top()
            .with_taskbar(false);

        let mut cancel = false;
        let mut finish: Option<(egui::Pos2, egui::Pos2)> = None;

        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("capture_overlay"), builder, |ctx, _class| {
            ctx.request_repaint();
            let rect = ctx.screen_rect();
            egui::CentralPanel::default()
                .frame(Frame::none().fill(Color32::from_rgb(18, 20, 26)))
                .show(ctx, |ui| {
                    // 1) 冻结画面：等比铺满视口
                    if let Some(tex) = &self.overlay.texture {
                        let tex_size = tex.size_vec2();
                        if tex_size.x > 0.0 && tex_size.y > 0.0 {
                            let scale = (rect.width() / tex_size.x).max(rect.height() / tex_size.y);
                            let shown = tex_size * scale;
                            let offset = egui::vec2(
                                (rect.width() - shown.x) * 0.5,
                                (rect.height() - shown.y) * 0.5,
                            );
                            let dst = egui::Rect::from_min_size(rect.min + offset, shown);
                            self.overlay.img_rect = dst;
                            self.overlay.fit_scale = scale;
                            ui.painter().image(
                                tex.id(),
                                dst,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                    }

                    // 2) 半透明蒙层
                    ui.painter().rect_filled(rect, Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 96));

                    // 3) 交互：整屏拖拽
                    let resp = ui.interact(rect, ui.id().with("capture"), egui::Sense::click_and_drag());
                    if resp.is_pointer_button_down_on() || resp.dragged() {
                        let pointer = ctx.pointer_interact_pos().unwrap_or(egui::Pos2::ZERO);
                        if self.overlay.drag_start.is_none() {
                            self.overlay.drag_start = Some(pointer);
                        }
                        self.overlay.drag_current = pointer;
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) || resp.secondary_clicked() {
                        cancel = true;
                    }
                    if self.overlay.drag_start.is_some() && !resp.is_pointer_button_down_on() {
                        finish = self.overlay.drag_start.map(|s| (s, self.overlay.drag_current));
                    }

                    // 4) 选区可视化
                    if let Some(start) = self.overlay.drag_start {
                        let cur = self.overlay.drag_current;
                        let sel = egui::Rect::from_two_pos(start, cur).intersect(rect);
                        if sel.width() > 2.0 && sel.height() > 2.0 {
                            // 选区外再压暗一层，突出选框
                            let dim = Color32::from_rgba_unmultiplied(0, 0, 0, 70);
                            let p = ui.painter();
                            p.rect_filled(
                                egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, sel.min.y)),
                                Rounding::ZERO,
                                dim,
                            );
                            p.rect_filled(
                                egui::Rect::from_min_max(egui::pos2(rect.min.x, sel.max.y), rect.max),
                                Rounding::ZERO,
                                dim,
                            );
                            p.rect_filled(
                                egui::Rect::from_min_max(egui::pos2(rect.min.x, sel.min.y), egui::pos2(sel.min.x, sel.max.y)),
                                Rounding::ZERO,
                                dim,
                            );
                            p.rect_filled(
                                egui::Rect::from_min_max(egui::pos2(sel.max.x, sel.min.y), egui::pos2(rect.max.x, sel.max.y)),
                                Rounding::ZERO,
                                dim,
                            );
                            p.rect_stroke(sel, Rounding::ZERO, Stroke::new(2.0_f32, Color32::from_rgb(99, 132, 255)));
                            // 尺寸标签
                            let label = format!("{} × {}", sel.width().round() as i32, sel.height().round() as i32);
                            let lpos = egui::pos2(sel.min.x, (sel.min.y - 26.0).max(rect.min.y + 4.0));
                            let lrect = egui::Rect::from_min_size(lpos, Vec2::new(96.0, 22.0));
                            p.rect_filled(lrect, Rounding::same(4.0), Color32::from_rgba_unmultiplied(20, 22, 30, 230));
                            p.text(
                                lrect.center(),
                                egui::Align2::CENTER_CENTER,
                                label,
                                FontId::proportional(13.0),
                                Color32::WHITE,
                            );
                        }
                    }

                    // 5) 顶部提示条
                    let hint = egui::Rect::from_center_size(
                        egui::pos2(rect.center().x, rect.min.y + 46.0),
                        Vec2::new(560.0, 44.0),
                    );
                    ui.painter().rect_filled(hint, Rounding::same(10.0), Color32::from_rgba_unmultiplied(20, 22, 30, 225));
                    ui.painter().text(
                        hint.center(),
                        egui::Align2::CENTER_CENTER,
                        "拖动框选二维码区域 · Esc / 右键取消",
                        FontId::proportional(16.0),
                        Color32::WHITE,
                    );
                });
        });

        if cancel {
            self.close_overlay();
            self.notify_info("已取消截图");
            return;
        }
        if let Some((start, cur)) = finish {
            let img_rect = self.overlay.img_rect;
            let scale = if self.overlay.fit_scale > 0.0 { self.overlay.fit_scale } else { 1.0 };
            if let Some(cap) = self.overlay.capture.take() {
                // 视口逻辑坐标 -> 图像像素坐标
                let to_img = |p: egui::Pos2| -> (i32, i32) {
                    let rx = (p.x - img_rect.min.x) / scale;
                    let ry = (p.y - img_rect.min.y) / scale;
                    (rx.round() as i32, ry.round() as i32)
                };
                let (x0, y0) = to_img(start);
                let (x1, y1) = to_img(cur);
                let ix = x0.min(x1).max(0) as u32;
                let iy = y0.min(y1).max(0) as u32;
                let iw = (x0.max(x1) - x0.min(x1)).max(0) as u32;
                let ih = (y0.max(y1) - y0.min(y1)).max(0) as u32;
                let iw = iw.min(cap.image.width().saturating_sub(ix));
                let ih = ih.min(cap.image.height().saturating_sub(iy));

                if iw < 8 || ih < 8 {
                    self.notify_error("选区太小，请重新框选");
                } else {
                    let texts = screen_capture::decode_region(&cap, ix, iy, iw, ih);
                    let links: Vec<String> = texts
                        .iter()
                        .flat_map(|t| t.lines())
                        .map(str::trim)
                        .filter(|l| l.to_ascii_lowercase().starts_with("otpauth://"))
                        .map(str::to_string)
                        .collect();
                    if links.is_empty() {
                        if texts.is_empty() {
                            self.notify_error("选区内未识别到二维码");
                        } else {
                            self.notify_error("识别到二维码，但不是 2FA 链接");
                        }
                    } else {
                        // 扫码成功直接写入文件，不再弹确认框
                        self.auto_import_links(links);
                    }
                }
            }
            self.close_overlay();
        }
    }

    fn close_overlay(&mut self) {
        self.overlay.active = false;
        self.overlay.capture = None;
        self.overlay.texture = None;
        self.overlay.drag_start = None;
        self.overlay.img_rect = egui::Rect::NOTHING;
        // 把主窗口挪回原位并置前
        if let Some((x, y)) = self.saved_window_pos.take() {
            if let Some(h) = screen_capture::find_window(WINDOW_TITLE) {
                screen_capture::move_back(h, x, y);
            }
        }
    }
}

fn draw_qr(ui: &mut Ui, rows: &[Vec<bool>], size: f32) {
    let n = rows.len();
    if n == 0 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(size, size), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(8.0), Color32::WHITE);
    let quiet = 4.0;
    let cell = (size - quiet * 2.0) / (n + 8) as f32;
    let offset = quiet + 4.0 * cell;
    for (y, row) in rows.iter().enumerate() {
        for (x, dark) in row.iter().enumerate() {
            if *dark {
                let p = rect.min + Vec2::new(offset + x as f32 * cell, offset + y as f32 * cell);
                painter.rect_filled(
                    egui::Rect::from_min_size(p, Vec2::splat(cell + 0.5)),
                    Rounding::ZERO,
                    Color32::BLACK,
                );
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_inner_size(Vec2::new(1280.0, 780.0))
            .with_min_inner_size(Vec2::new(760.0, 460.0))
            .with_icon(load_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "AuthKey",
        options,
        Box::new(|cc| {
            install_chinese_font(&cc.egui_ctx);
            let app = App::new();
            let theme_tx = app.tx.clone();
            system_theme::watch(Box::new(move |dark| {
                let _ = theme_tx.send(AsyncEvent::ThemeChanged(dark));
            }));
            Ok(Box::new(app))
        }),
    )
}

/// 从 Windows 系统字体目录加载中文字体（不打包进 exe，保持单文件小巧）。
fn install_chinese_font(ctx: &egui::Context) {
    // 优先使用微软雅黑（现代 UI 字体），其次等线 / 黑体
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "cjk".to_owned(),
                egui::FontData::from_owned(bytes),
            );
            // 作为首选字体（这些字体同时含拉丁字形，观感统一）
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.insert(0, "cjk".to_owned());
            }
            // 等宽字体用于验证码数字；把中文作为后备
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                family.push("cjk".to_owned());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
}

/// 应用图标：编译期嵌入 assets/icon.png（与 exe 资源段图标一致）。
fn load_icon() -> egui::IconData {
    const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
    match image::load_from_memory(ICON_PNG) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            egui::IconData {
                rgba: rgba.as_raw().clone(),
                width: rgba.width(),
                height: rgba.height(),
            }
        }
        Err(_) => egui::IconData {
            rgba: vec![0, 0, 0, 0],
            width: 1,
            height: 1,
        },
    }
}

