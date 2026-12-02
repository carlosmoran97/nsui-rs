use eframe::egui::{self, Color32, RichText};
use nsui::{
    artwork,
    build::{self, Runtime},
    catalog::{self, Layout},
    project::Project,
    rom::{self, RomInfo},
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

pub fn launch(runtime: Runtime, file: Option<PathBuf>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1080., 820.])
            .with_min_inner_size([850., 650.])
            .with_title("NSUI for Mac"),
        ..Default::default()
    };
    eframe::run_native(
        "NSUI for Mac",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            let mut style = (*cc.egui_ctx.style()).clone();
            style.spacing.item_spacing = egui::vec2(10., 9.);
            style.spacing.button_padding = egui::vec2(12., 7.);
            style.visuals.panel_fill = Color32::from_rgb(19, 24, 34);
            style.visuals.window_fill = Color32::from_rgb(23, 29, 41);
            style.visuals.selection.bg_fill = Color32::from_rgb(35, 86, 115);
            cc.egui_ctx.set_style(style);
            let mut app = App::new(runtime);
            if let Some(path) = file {
                app.open(&path);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Open desktop window: {e}"))
}
enum Event {
    Log(String),
    Done(Result<PathBuf, String>),
}
struct App {
    runtime: Runtime,
    p: Project,
    project_path: Option<PathBuf>,
    info: Option<RomInfo>,
    tab: usize,
    message: String,
    logs: Vec<String>,
    receiver: Option<mpsc::Receiver<Event>>,
    last_output: Option<PathBuf>,
    preview: Option<egui::TextureHandle>,
    preview_key: String,
    core_json: String,
    buttons_json: String,
    config_error: Option<String>,
}
impl App {
    fn new(runtime: Runtime) -> Self {
        Self {
            runtime,
            p: Project::default(),
            project_path: None,
            info: None,
            tab: 0,
            message: "Open a ROM to start a project.".into(),
            logs: vec![],
            receiver: None,
            last_output: None,
            preview: None,
            preview_key: String::new(),
            core_json: "{}".into(),
            buttons_json: "{}".into(),
            config_error: None,
        }
    }
    fn error(&mut self, e: impl std::fmt::Display) {
        self.message = format!("{e}");
    }
    fn open(&mut self, path: &Path) {
        let result = if path.extension().is_some_and(|e| e == "json") {
            Project::load(path).map(|p| (p, Some(path.to_path_buf())))
        } else {
            Project::from_rom(path, None)
                .or_else(|_| Project::from_rom(path, Some(&self.p.platform)))
                .map(|p| (p, None))
        };
        match result {
            Ok((p, saved)) => {
                self.info = rom::inspect(&p.rom, Some(&p.platform)).ok();
                self.p = p;
                self.project_path = saved;
                self.preview_key.clear();
                self.core_json = serde_json::to_string_pretty(&self.p.core_options).unwrap();
                self.buttons_json = serde_json::to_string_pretty(&self.p.button_map).unwrap();
                self.config_error = None;
                self.message =
                    "Project ready. Review the title and injection method, then export CIA.".into();
                self.last_output = None;
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }
    fn open_rom(&mut self) {
        if let Some(path) = rfd::FileDialog::new().set_title("Choose a ROM").pick_file() {
            // Inspect by contents and extension; fall back to the selected console for .bin.
            match Project::from_rom(&path, None)
                .or_else(|_| Project::from_rom(&path, Some(&self.p.platform)))
            {
                Ok(p) => {
                    self.p = p;
                    self.info = rom::inspect(&path, Some(&self.p.platform)).ok();
                    self.project_path = None;
                    self.preview_key.clear();
                    self.last_output = None;
                    self.core_json = "{}".into();
                    self.buttons_json = "{}".into();
                    self.config_error = None;
                    self.message = "ROM loaded. Review the settings before export.".into();
                }
                Err(e) => self.error(format!("{e:#}")),
            }
        }
    }
    fn save(&mut self, save_as: bool) {
        if let Err(e) = self.sync_options() {
            self.error(e);
            return;
        }
        let path = if !save_as {
            self.project_path.clone()
        } else {
            None
        }
        .or_else(|| {
            rfd::FileDialog::new()
                .set_file_name(format!("{}.nsui.json", self.p.short_title))
                .add_filter("NSUI project", &["json"])
                .save_file()
        });
        if let Some(path) = path {
            match self.p.save(&path) {
                Ok(()) => {
                    self.message = format!("Saved {}", path.display());
                    self.project_path = Some(path);
                }
                Err(e) => self.error(e),
            }
        }
    }
    fn start_build(&mut self, ctx: &egui::Context) {
        if let Err(e) = self.sync_options() {
            self.error(e);
            return;
        }
        if let Err(e) = self.p.validate() {
            self.error(e);
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export CIA")
            .set_file_name(format!("{}.cia", self.p.short_title))
            .add_filter("3DS CIA", &["cia"])
            .save_file()
        else {
            return;
        };
        let p = self.p.clone();
        let runtime = self.runtime.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.logs.clear();
        self.last_output = None;
        self.tab = 3;
        self.message = "Building CIA…".into();
        std::thread::spawn(move || {
            let result = build::export(&p, &runtime, &path, true, &mut |s| {
                let _ = tx.send(Event::Log(s));
                ctx.request_repaint();
            })
            .map(|_| path)
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Event::Done(result));
            ctx.request_repaint();
        });
    }
    fn sync_options(&mut self) -> anyhow::Result<()> {
        self.p.core_options = serde_json::from_str(&self.core_json)
            .map_err(|e| anyhow::anyhow!("Core options: {e}"))?;
        self.p.button_map = serde_json::from_str(&self.buttons_json)
            .map_err(|e| anyhow::anyhow!("Button mapping: {e}"))?;
        self.config_error = None;
        Ok(())
    }
    fn preview(&mut self, ctx: &egui::Context) {
        let key = format!(
            "{}|{}|{:?}",
            self.p.short_title, self.p.platform, self.p.banner_image
        );
        if key != self.preview_key {
            let img = if let Some(path) = &self.p.banner_image {
                artwork::load(path).map(|i| artwork::fit(&i, 256, 128))
            } else {
                Ok(artwork::default_banner(
                    &self.p.short_title,
                    catalog::platform(&self.p.platform)
                        .map(|p| p.name)
                        .unwrap_or("NSUI"),
                ))
            };
            if let Ok(img) = img {
                let color = egui::ColorImage::from_rgb([256, 128], img.as_raw());
                self.preview =
                    Some(ctx.load_texture("banner-preview", color, egui::TextureOptions::LINEAR));
            }
            self.preview_key = key;
        }
    }
    fn general(&mut self, ui: &mut egui::Ui) {
        ui.heading("Game and title");
        ui.label(
            RichText::new("The name and icon shown in the 3DS HOME Menu.").color(Color32::GRAY),
        );
        ui.add_space(10.);
        egui::Grid::new("titles")
            .num_columns(2)
            .min_col_width(120.)
            .spacing([14., 12.])
            .show(ui, |ui| {
                ui.label("Short title");
                ui.add(egui::TextEdit::singleline(&mut self.p.short_title).desired_width(380.));
                ui.end_row();
                ui.label("Long title");
                ui.add(
                    egui::TextEdit::multiline(&mut self.p.long_title)
                        .desired_width(380.)
                        .desired_rows(2),
                );
                ui.end_row();
                ui.label("Publisher");
                ui.add(egui::TextEdit::singleline(&mut self.p.publisher).desired_width(380.));
                ui.end_row();
                ui.label("Injection method");
                let platform = catalog::platform(&self.p.platform).unwrap();
                egui::ComboBox::from_id_salt("engine")
                    .selected_text(
                        platform
                            .engine(&self.p.engine)
                            .map(|e| e.name)
                            .unwrap_or("Select method"),
                    )
                    .width(360.)
                    .show_ui(ui, |ui| {
                        for e in platform.engines {
                            ui.selectable_value(&mut self.p.engine, e.id.into(), e.name);
                        }
                    });
                ui.end_row();
            });
        if let Some(engine) = catalog::platform(&self.p.platform)
            .ok()
            .and_then(|p| p.engine(&self.p.engine).ok())
        {
            if let Some(bios) = engine.bios {
                ui.add_space(8.);
                file_row(
                    ui,
                    &format!("BIOS ({bios})"),
                    &mut self.p.bios,
                    &["bin", "rom", "img"],
                );
            }
            if engine.layout == Layout::GbaVc {
                ui.add_space(16.);
                ui.separator();
                ui.heading("GBA Virtual Console");
                egui::ComboBox::from_label("Save type")
                    .selected_text(save_label(self.p.gba_save_type))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.p.gba_save_type, None, "Detect from ROM");
                        for n in 0..=15 {
                            ui.selectable_value(
                                &mut self.p.gba_save_type,
                                Some(n),
                                save_label(Some(n)),
                            );
                        }
                    });
                ui.checkbox(&mut self.p.gba_original_colors, "Original colors");
                ui.add(
                    egui::Slider::new(&mut self.p.gba_ghosting, 0..=255).text("Screen ghosting"),
                );
            }
            if engine.layout == Layout::Retroarch {
                ui.add_space(16.);
                ui.separator();
                ui.heading("Emulator options");
                ui.checkbox(&mut self.p.smooth, "Smooth scaling");
                ui.checkbox(&mut self.p.rewind, "Enable rewind");
                ui.checkbox(&mut self.p.auto_save, "Automatically save and load state");
            }
        }
        ui.add_space(12.);
        ui.horizontal(|ui| {
            ui.label("Screen size");
            ui.add(
                egui::DragValue::new(&mut self.p.screen_size[0])
                    .range(1..=400)
                    .suffix(" px"),
            );
            ui.label("×");
            ui.add(
                egui::DragValue::new(&mut self.p.screen_size[1])
                    .range(1..=240)
                    .suffix(" px"),
            );
            if ui.small_button("Native size").clicked() {
                self.p.screen_size = catalog::platform(&self.p.platform).unwrap().size;
            }
        });
        if let Some(info) = &self.info {
            ui.add_space(12.);
            for warning in &info.warnings {
                ui.colored_label(Color32::from_rgb(242, 193, 111), warning);
            }
        }
    }
    fn artwork(&mut self, ui: &mut egui::Ui) {
        ui.heading("HOME Menu artwork");
        ui.label("PNG, JPEG, or BMP. Images are fitted to the 3DS dimensions.");
        ui.add_space(12.);
        file_row(
            ui,
            "Icon image",
            &mut self.p.icon,
            &["png", "jpg", "jpeg", "bmp"],
        );
        file_row(
            ui,
            "Banner image",
            &mut self.p.banner_image,
            &["png", "jpg", "jpeg", "bmp"],
        );
        file_row(
            ui,
            "Banner sound",
            &mut self.p.banner_audio,
            &["wav", "ogg"],
        );
        file_row(
            ui,
            "Import banner binary",
            &mut self.p.banner_binary,
            &["bnr", "bin"],
        );
        file_row(
            ui,
            "Bottom screen image",
            &mut self.p.bottom_image,
            &["png", "jpg", "jpeg", "bmp"],
        );
        ui.add_space(12.);
        ui.label("Banner preview");
        if let Some(tex) = &self.preview {
            ui.image((tex.id(), egui::vec2(512., 256.)));
        }
        ui.label(
            RichText::new(
                "Export uses a flat banner. An imported .bnr preserves its own model and audio.",
            )
            .small()
            .color(Color32::GRAY),
        );
    }
    fn advanced(&mut self, ui: &mut egui::Ui) {
        ui.heading("Title identity");
        ui.label("Keep the same unique ID when updating an existing install. Use a different ID for each game.");
        ui.horizontal(|ui| {
            ui.label("Unique ID");
            ui.add(egui::TextEdit::singleline(&mut self.p.unique_id).desired_width(90.));
            ui.label("Product code");
            ui.add(egui::TextEdit::singleline(&mut self.p.product_code).desired_width(80.));
        });
        if let Ok(id) = self.p.title_id() {
            ui.monospace(format!("Title ID: {id:016X}"));
        }
        ui.horizontal(|ui| {
            ui.label("Version");
            for (n, max) in [63, 63, 15].into_iter().enumerate() {
                ui.add(egui::DragValue::new(&mut self.p.version[n]).range(0..=max));
                if n < 2 {
                    ui.label(".");
                }
            }
        });
        ui.checkbox(&mut self.p.show_activity, "Show in Activity Log");
        ui.add_space(12.);
        ui.separator();
        ui.heading("IPS patches");
        ui.label("Applied in order, before injection.");
        let mut remove = None;
        for (i, path) in self.p.patches.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.p.patches.remove(i);
        }
        if ui.button("Add IPS patch…").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("IPS patch", &["ips"])
                .pick_file()
        {
            self.p.patches.push(path);
        }
        if catalog::platform(&self.p.platform)
            .ok()
            .and_then(|p| p.engine(&self.p.engine).ok())
            .is_some_and(|e| e.layout == Layout::Retroarch)
        {
            ui.add_space(12.);
            egui::CollapsingHeader::new("RetroArch core options (JSON)").show(ui, |ui| {
                ui.label("Example: {\"mgba_frameskip\": \"0\"}");
                if ui
                    .add(
                        egui::TextEdit::multiline(&mut self.core_json)
                            .code_editor()
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    match serde_json::from_str(&self.core_json) {
                        Ok(v) => {
                            self.p.core_options = v;
                            self.config_error = None;
                        }
                        Err(e) => self.config_error = Some(format!("Core options: {e}")),
                    }
                }
            });
            egui::CollapsingHeader::new("Button mapping (JSON)").show(ui, |ui| {
                ui.label("RetroPad action to physical 3DS index. Example: {\"a\": 0, \"b\": 8}");
                if ui
                    .add(
                        egui::TextEdit::multiline(&mut self.buttons_json)
                            .code_editor()
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    match serde_json::from_str(&self.buttons_json) {
                        Ok(v) => {
                            self.p.button_map = v;
                            self.config_error = None;
                        }
                        Err(e) => self.config_error = Some(format!("Button mapping: {e}")),
                    }
                }
            });
        }
        if let Some(error) = &self.config_error {
            ui.colored_label(Color32::LIGHT_RED, error);
        }
    }
}
fn file_row(ui: &mut egui::Ui, label: &str, path: &mut Option<PathBuf>, extensions: &[&str]) {
    ui.horizontal(|ui| {
        ui.add_sized([145., 22.], egui::Label::new(label));
        if ui.button("Choose…").clicked()
            && let Some(p) = rfd::FileDialog::new()
                .set_title(label)
                .add_filter(label, extensions)
                .pick_file()
        {
            *path = Some(p);
        }
        ui.label(
            path.as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Default".into()),
        );
        if path.is_some() && ui.small_button("Clear").clicked() {
            *path = None;
        }
    });
}
fn save_label(n: Option<u8>) -> &'static str {
    match n {
        None => "Detect from ROM",
        Some(0) => "0 · EEPROM 8 Kbit",
        Some(1) => "1 · EEPROM 8 Kbit (alternate)",
        Some(2) => "2 · EEPROM 8 KiB",
        Some(3) => "3 · EEPROM 8 KiB (alternate)",
        Some(4) => "4 · Flash 64 KiB (Atmel + RTC)",
        Some(5) => "5 · Flash 64 KiB (Atmel)",
        Some(6) => "6 · Flash 64 KiB (SST + RTC)",
        Some(7) => "7 · Flash 64 KiB (SST)",
        Some(8) => "8 · Flash 64 KiB (Panasonic + RTC)",
        Some(9) => "9 · Flash 64 KiB (Panasonic)",
        Some(10) => "10 · Flash 128 KiB + RTC",
        Some(11) => "11 · Flash 128 KiB",
        Some(12) => "12 · Flash 128 KiB (Sanyo + RTC)",
        Some(13) => "13 · Flash 128 KiB (Sanyo)",
        Some(14) => "14 · SRAM / FRAM 32 KiB",
        _ => "15 · No save",
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut completed = None;
        if let Some(rx) = &self.receiver {
            for event in rx.try_iter() {
                match event {
                    Event::Log(s) => self.logs.push(s),
                    Event::Done(result) => completed = Some(result),
                }
            }
        }
        if let Some(result) = completed {
            self.receiver = None;
            match result {
                Ok(path) => {
                    self.message = format!("CIA exported and hashes verified: {}", path.display());
                    self.last_output = Some(path);
                }
                Err(e) => {
                    self.logs.push(format!("ERROR: {e}"));
                    self.message = format!("Build failed: {e}");
                }
            }
        }
        let busy = self.receiver.is_some();
        if !busy {
            let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
            if let Some(path) = dropped {
                self.open(&path);
            }
        }
        if busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.preview(ctx);
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.add_space(5.);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("NSUI")
                        .size(28.)
                        .strong()
                        .color(Color32::from_rgb(112, 211, 255)),
                );
                ui.label(RichText::new("FOR MAC").small().color(Color32::GRAY));
                ui.add_space(18.);
                ui.add_enabled_ui(!busy, |ui| {
                    if ui.button("Open ROM…").clicked() {
                        self.open_rom();
                    }
                    if ui.button("Open project…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("NSUI project", &["json"])
                            .pick_file()
                    {
                        self.open(&path);
                    }
                    if ui.button("Save project").clicked() {
                        self.save(false);
                    }
                    if ui.small_button("Save as…").clicked() {
                        self.save(true);
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !busy && self.info.is_some(),
                            egui::Button::new(RichText::new("Export CIA…").strong())
                                .fill(Color32::from_rgb(32, 104, 138)),
                        )
                        .clicked()
                    {
                        self.start_build(ctx);
                    }
                });
            });
            ui.add_space(5.);
        });
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if busy {
                    ui.spinner();
                }
                ui.label(&self.message);
            });
        });
        egui::SidePanel::left("consoles")
            .resizable(false)
            .exact_width(208.)
            .show(ctx, |ui| {
                ui.add_space(14.);
                ui.label(RichText::new("CONSOLE").small().color(Color32::GRAY));
                ui.add_space(8.);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        for plat in catalog::PLATFORMS {
                            if ui
                                .selectable_label(self.p.platform == plat.id, plat.name)
                                .clicked()
                                && self.p.platform != plat.id
                            {
                                self.p.platform = plat.id.into();
                                self.p.engine = plat.engines[0].id.into();
                                self.p.screen_size = plat.size;
                                if !self.p.rom.as_os_str().is_empty() {
                                    self.info = rom::inspect(&self.p.rom, Some(plat.id)).ok();
                                }
                                self.preview_key.clear();
                            }
                        }
                    });
                });
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(12.);
            if let Some(info) = &self.info {
                ui.label(
                    RichText::new(self.p.rom.file_name().unwrap_or_default().to_string_lossy())
                        .size(19.)
                        .strong(),
                );
                ui.label(
                    RichText::new(format!(
                        "{} · {:.2} MiB · CRC32 {:08X}",
                        catalog::platform(&self.p.platform).unwrap().name,
                        info.size as f64 / 1048576.,
                        info.crc32
                    ))
                    .color(Color32::GRAY),
                );
            } else {
                ui.heading("Bring your games to 3DS");
                ui.label("Choose a console and open a ROM to create an installable CIA.");
            }
            ui.add_space(12.);
            ui.horizontal(|ui| {
                for (i, name) in ["Game & settings", "Artwork", "Advanced", "Build log"]
                    .into_iter()
                    .enumerate()
                {
                    ui.selectable_value(&mut self.tab, i, name);
                }
            });
            ui.separator();
            ui.add_space(8.);
            if self.tab == 3 {
                ui.horizontal(|ui| {
                    ui.heading("Build log");
                    if let Some(path) = &self.last_output
                        && ui.button("Show in Finder").clicked()
                    {
                        let _ = std::process::Command::new("/usr/bin/open")
                            .arg("-R")
                            .arg(path)
                            .spawn();
                    }
                });
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.logs {
                            ui.monospace(line);
                        }
                    });
            } else {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_enabled_ui(!busy, |ui| match self.tab {
                        0 => self.general(ui),
                        1 => self.artwork(ui),
                        _ => self.advanced(ui),
                    });
                });
            }
        });
    }
}
