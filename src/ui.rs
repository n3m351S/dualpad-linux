use crate::{
    controller::{ControllerModel, ControllerTransport, MonitorSnapshot, PadState},
    i18n::{self, Locale},
    profile::{self, Profile},
    tray::{self, TrayAction, TrayController, TrayPreferences},
};
use eframe::egui::{self, Color32, CornerRadius, Event, Pos2, Rect, Sense, Stroke, Vec2};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
        Arc, RwLock,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Profiles,
    Lighting,
    VirtualGamepad,
    Settings,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ControllerPresentation {
    Waiting,
    Visible {
        model: ControllerModel,
        transport: Option<ControllerTransport>,
        demo: bool,
    },
}

fn controller_presentation(
    pads: &[PadState],
    demo_model: Option<ControllerModel>,
) -> ControllerPresentation {
    if let Some(model) = demo_model {
        return ControllerPresentation::Visible {
            model,
            transport: None,
            demo: true,
        };
    }
    pads.iter()
        .find(|pad| pad.physical)
        .and_then(|pad| pad.model.map(|model| (model, pad.transport)))
        .map_or(ControllerPresentation::Waiting, |(model, transport)| {
            ControllerPresentation::Visible {
                model,
                transport,
                demo: false,
            }
        })
}

const RAINBOW_SPEED_MIN: f32 = 0.02;
const RAINBOW_SPEED_MAX: f32 = 1.0;
const RAINBOW_HUE_PERIOD_DEGREES: f32 = 360.0;
const RAINBOW_HUE_SECTOR_DEGREES: f32 = 60.0;
const RAINBOW_HSV_SATURATION: f32 = 1.0;
const RAINBOW_HSV_VALUE: f32 = 1.0;
const UI_REPAINT_INTERVAL_MS: u64 = 8;

#[derive(Default)]
struct RainbowAnimation {
    hue_degrees: f32,
}

impl RainbowAnimation {
    fn advance(&mut self, elapsed_seconds: f32, cycles_per_second: f32) {
        if elapsed_seconds.is_finite() && cycles_per_second.is_finite() {
            self.hue_degrees = (self.hue_degrees
                + elapsed_seconds.max(0.0)
                    * cycles_per_second.clamp(RAINBOW_SPEED_MIN, RAINBOW_SPEED_MAX)
                    * RAINBOW_HUE_PERIOD_DEGREES)
                .rem_euclid(RAINBOW_HUE_PERIOD_DEGREES);
        }
    }

    fn color(&self) -> [u8; 3] {
        hsv_to_rgb(self.hue_degrees)
    }

    fn frame(
        &mut self,
        enabled: bool,
        elapsed_seconds: f32,
        cycles_per_second: f32,
    ) -> Option<[u8; 3]> {
        if enabled {
            self.advance(elapsed_seconds, cycles_per_second);
            Some(self.color())
        } else {
            None
        }
    }
}

fn hsv_to_rgb(hue_degrees: f32) -> [u8; 3] {
    let hue = if hue_degrees.is_finite() {
        hue_degrees.rem_euclid(RAINBOW_HUE_PERIOD_DEGREES)
    } else {
        0.0
    };
    let chroma = RAINBOW_HSV_SATURATION * RAINBOW_HSV_VALUE;
    let secondary =
        chroma * (1.0 - ((hue / RAINBOW_HUE_SECTOR_DEGREES).rem_euclid(2.0) - 1.0).abs());
    let (red, green, blue) = match hue {
        h if h < RAINBOW_HUE_SECTOR_DEGREES => (chroma, secondary, 0.0),
        h if h < RAINBOW_HUE_SECTOR_DEGREES * 2.0 => (secondary, chroma, 0.0),
        h if h < RAINBOW_HUE_SECTOR_DEGREES * 3.0 => (0.0, chroma, secondary),
        h if h < RAINBOW_HUE_SECTOR_DEGREES * 4.0 => (0.0, secondary, chroma),
        h if h < RAINBOW_HUE_SECTOR_DEGREES * 5.0 => (secondary, 0.0, chroma),
        _ => (chroma, 0.0, secondary),
    };
    [red, green, blue].map(|channel| (channel * 255.0).round() as u8)
}

fn lightbar_output(manual: [u8; 3], rainbow: Option<[u8; 3]>) -> [u8; 3] {
    rainbow.unwrap_or(manual)
}

fn rainbow_should_stop(was_connected: bool, is_connected: bool) -> bool {
    was_connected && !is_connected
}

pub struct ControlApp {
    receiver: Receiver<MonitorSnapshot>,
    active_profile: Arc<RwLock<Profile>>,
    rumble_test_requested: Arc<AtomicBool>,
    shutdown_requested: Arc<AtomicBool>,
    demo_mode_enabled: Arc<AtomicBool>,
    demo_model: Option<ControllerModel>,
    locale: Locale,
    locale_path: Option<PathBuf>,
    tray_preferences: TrayPreferences,
    startup_hidden: bool,
    tray_path: Option<PathBuf>,
    tray: Option<TrayController>,
    monitor_thread: Option<std::thread::JoinHandle<()>>,
    rumble_button_held: bool,
    rainbow_paused: bool,
    rainbow_animation: RainbowAnimation,
    rainbow_last_tick: Instant,
    pads: Vec<PadState>,
    monitor_status: String,
    profiles: Vec<Profile>,
    selected: usize,
    page: Page,
    io_path: String,
    notice: String,
    screenshot: Option<PathBuf>,
    screenshot_sent: bool,
    frames: u32,
    self_test: Option<PathBuf>,
    started: Instant,
    simulated_frames: u32,
    action_frames: u32,
    hud_drawn: bool,
}

impl ControlApp {
    pub fn new(
        _cc: &eframe::CreationContext<'_>,
        receiver: Receiver<MonitorSnapshot>,
        active_profile: Arc<RwLock<Profile>>,
        rumble_test_requested: Arc<AtomicBool>,
        shutdown_requested: Arc<AtomicBool>,
        demo_mode_enabled: Arc<AtomicBool>,
        demo_model: Option<ControllerModel>,
        tray_preferences: TrayPreferences,
        startup_hidden: bool,
        tray_path: Option<PathBuf>,
        monitor_thread: std::thread::JoinHandle<()>,
        screenshot: Option<PathBuf>,
        self_test: Option<PathBuf>,
    ) -> Self {
        let (profiles, load_errors) = profile::load_all();
        let selected = profile::load_active_name()
            .and_then(|name| profiles.iter().position(|profile| profile.name == name))
            .unwrap_or(0);
        if let Some(profile) = profiles.get(selected) {
            if let Ok(mut active) = active_profile.write() {
                *active = profile.clone();
            }
        }
        let locale_path = i18n::preference_path();
        let locale = locale_path
            .as_deref()
            .map_or_else(Locale::detect_system, |path| {
                i18n::load_locale(path, Locale::detect_system())
            });
        let tray = match TrayController::new(locale) {
            Ok(tray) => {
                eprintln!("DualPad: bandeja inicializada.");
                Some(tray)
            }
            Err(error) => {
                eprintln!("DualPad: falha ao inicializar bandeja: {error}");
                None
            }
        };
        let notice = if load_errors.is_empty() {
            i18n::text(locale, "notice.profile_load")
        } else {
            load_errors.join(" · ")
        };
        Self {
            receiver,
            active_profile,
            rumble_test_requested,
            shutdown_requested,
            demo_mode_enabled,
            demo_model,
            locale,
            locale_path,
            tray_preferences,
            startup_hidden,
            tray_path,
            tray,
            monitor_thread: Some(monitor_thread),
            rumble_button_held: false,
            rainbow_paused: false,
            rainbow_animation: RainbowAnimation::default(),
            rainbow_last_tick: Instant::now(),
            pads: Vec::new(),
            monitor_status: "Aguardando dispositivos HID".into(),
            profiles,
            selected,
            page: Page::Home,
            io_path: String::new(),
            notice,
            screenshot,
            screenshot_sent: false,
            frames: 0,
            self_test,
            started: Instant::now(),
            simulated_frames: 0,
            action_frames: 0,
            hud_drawn: false,
        }
    }

    fn current(&mut self) -> &mut Profile {
        if self.profiles.is_empty() {
            self.profiles.push(Profile::default());
        }
        let index = self.selected.min(self.profiles.len() - 1);
        &mut self.profiles[index]
    }

    fn primary_pad(&self) -> PadState {
        self.pads
            .iter()
            .find(|pad| pad.physical && pad.model.is_some())
            .cloned()
            .unwrap_or_default()
    }

    fn presentation(&self) -> ControllerPresentation {
        controller_presentation(&self.pads, self.demo_model)
    }

    fn tr(&self, key: &str) -> String {
        i18n::text(self.locale, key)
    }

    fn tr_dynamic(&self, source: &str) -> String {
        i18n::dynamic_text(self.locale, source)
    }

    fn _draw_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("navigation")
            .exact_width(228.0)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(15, 22, 35))
                    .inner_margin(egui::Margin::same(18)),
            )
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.painter().circle_filled(
                        ui.min_rect().min + Vec2::new(13.0, 14.0),
                        11.0,
                        Color32::from_rgb(61, 221, 193),
                    );
                    ui.vertical(|ui| {
                        ui.heading(
                            egui::RichText::new("DualPad")
                                .color(Color32::WHITE)
                                .strong(),
                        );
                        ui.label(
                            egui::RichText::new("CONTROLES LINUX")
                                .size(10.0)
                                .color(Color32::from_rgb(130, 151, 174)),
                        );
                    });
                });
                ui.add_space(34.0);
                ui.label(
                    egui::RichText::new("DEVICE")
                        .size(10.0)
                        .strong()
                        .color(Color32::from_rgb(125, 146, 170)),
                );
                ui.add_space(8.0);
                let presentation = self.presentation();
                let (status, status_color) = match presentation {
                    ControllerPresentation::Waiting => {
                        ("Waiting for controller", Color32::from_rgb(226, 164, 87))
                    }
                    ControllerPresentation::Visible { demo: true, .. } => {
                        ("DEMO MODE preview", Color32::from_rgb(82, 171, 255))
                    }
                    ControllerPresentation::Visible {
                        model, demo: false, ..
                    } => (model.display_name(), Color32::from_rgb(61, 221, 193)),
                };
                ui.horizontal(|ui| {
                    ui.painter().circle_filled(
                        ui.min_rect().min + Vec2::new(5.0, 9.0),
                        4.0,
                        status_color,
                    );
                    ui.label(
                        egui::RichText::new(status)
                            .size(12.0)
                            .color(Color32::from_rgb(217, 226, 237)),
                    );
                });
                ui.add_space(26.0);
                ui.label(
                    egui::RichText::new("NAVIGATION")
                        .size(10.0)
                        .strong()
                        .color(Color32::from_rgb(125, 146, 170)),
                );
                ui.add_space(6.0);
                for (page, label, icon) in [
                    (Page::Home, "Home", "◉"),
                    (Page::Profiles, "Profiles", "▤"),
                    (Page::Lighting, "Lighting & Vibration", "◉"),
                    (Page::VirtualGamepad, "Virtual Gamepad", "⌘"),
                    (Page::Settings, "Settings", "⚙"),
                ] {
                    let active = self.page == page;
                    let button = egui::Button::new(
                        egui::RichText::new(format!("  {icon}    {label}"))
                            .color(if active {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(171, 187, 206)
                            })
                            .size(14.0),
                    )
                    .fill(if active {
                        Color32::from_rgb(24, 66, 116)
                    } else {
                        Color32::TRANSPARENT
                    })
                    .corner_radius(8.0)
                    .min_size(Vec2::new(ui.available_width(), 40.0));
                    if ui.add(button).clicked() {
                        self.page = page;
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(
                        egui::RichText::new("0.1.0  ·  Linux nativo")
                            .size(11.0)
                            .color(Color32::from_rgb(107, 128, 150)),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("Leitura HID experimental")
                            .size(11.0)
                            .color(Color32::from_rgb(107, 128, 150)),
                    );
                });
            });
    }

    fn quit_application(&self, ctx: &egui::Context) {
        self.rumble_test_requested.store(false, Ordering::Release);
        self.shutdown_requested.store(true, Ordering::Release);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn draw_topbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("reference_navigation")
            .exact_height(74.0)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(10, 20, 38))
                    .inner_margin(egui::Margin::symmetric(18, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(4.0);
                    let (brand_rect, _) =
                        ui.allocate_exact_size(Vec2::new(88.0, 54.0), Sense::hover());
                    let mark_rect = Rect::from_min_size(
                        brand_rect.min + Vec2::new(-5.0, 0.0),
                        Vec2::new(38.0, 34.0),
                    );
                    draw_dualpad_mark(ui, mark_rect);
                    ui.painter().text(
                        Pos2::new(mark_rect.center().x, brand_rect.min.y + 36.0),
                        egui::Align2::CENTER_TOP,
                        "DualPad",
                        egui::FontId::proportional(11.0),
                        Color32::from_rgb(238, 235, 244),
                    );
                    ui.add_space(22.0);
                    for (page, key) in [
                        (Page::Home, "nav.home"),
                        (Page::Profiles, "nav.profiles"),
                        (Page::Lighting, "nav.lighting"),
                        (Page::VirtualGamepad, "nav.virtual_gamepad"),
                        (Page::Settings, "nav.settings"),
                    ] {
                        let label = i18n::text(self.locale, key);
                        let active = self.page == page;
                        let button = egui::Button::new(
                            egui::RichText::new(label).size(13.0).color(if active {
                                Color32::from_rgb(247, 245, 251)
                            } else {
                                Color32::from_rgb(181, 174, 194)
                            }),
                        )
                        .fill(if active {
                            Color32::from_rgb(24, 66, 116)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .corner_radius(7.0)
                        .min_size(Vec2::new(if active { 104.0 } else { 92.0 }, 42.0));
                        if ui.add(button).clicked() {
                            self.page = page;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.link(i18n::text(self.locale, "nav.about")).clicked() {
                            self.page = Page::About;
                        }
                        if ui.button(i18n::text(self.locale, "tray.quit")).clicked() {
                            self.quit_application(ctx);
                        }
                    });
                });
            });
    }

    fn draw_header(&self, ui: &mut egui::Ui, title: &str, subtitle: &str) {
        let title = self.tr(title);
        let subtitle = self.tr(subtitle);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.heading(
                    egui::RichText::new(title)
                        .size(25.0)
                        .strong()
                        .color(Color32::from_rgb(236, 242, 249)),
                );
                ui.label(
                    egui::RichText::new(subtitle)
                        .size(13.0)
                        .color(Color32::from_rgb(147, 164, 185)),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(i18n::text(
                        self.locale,
                        match self.presentation() {
                            ControllerPresentation::Waiting => "status.waiting",
                            ControllerPresentation::Visible { demo: true, .. } => "status.demo",
                            ControllerPresentation::Visible { demo: false, .. } => {
                                "status.connected"
                            }
                        },
                    ))
                    .size(12.0)
                    .color(match self.presentation() {
                        ControllerPresentation::Waiting => Color32::from_rgb(230, 174, 93),
                        ControllerPresentation::Visible { demo: true, .. } => {
                            Color32::from_rgb(85, 165, 255)
                        }
                        ControllerPresentation::Visible { demo: false, .. } => {
                            Color32::from_rgb(75, 217, 181)
                        }
                    }),
                );
            });
        });
        ui.add_space(20.0);
    }

    fn card<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
        egui::Frame::new()
            .fill(Color32::from_rgb(16, 29, 49))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(38, 59, 86)))
            .corner_radius(12.0)
            .inner_margin(16.0)
            .show(ui, add_contents)
            .inner
    }

    fn home_page(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        self.draw_header(ui, "home.title", "home.subtitle");
        let presentation = self.presentation();
        let pad = self.primary_pad();
        ui.columns(2, |cols| {
            Self::card(&mut cols[0], |ui| match presentation {
                ControllerPresentation::Visible { model, .. } => {
                    controller_art(ui, model);
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(model.display_name())
                            .size(20.0)
                            .strong(),
                    );
                    ui.label(
                        egui::RichText::new(model.console_name())
                            .color(Color32::from_rgb(0, 153, 255)),
                    );
                }
                ControllerPresentation::Waiting => {
                    ui.add_space(42.0);
                    ui.label(
                        egui::RichText::new(i18n::text(locale, "home.no_controller"))
                            .size(21.0)
                            .strong(),
                    );
                    ui.label(i18n::text(locale, "home.connect_hint"));
                    ui.add_space(22.0);
                    ui.label(
                        egui::RichText::new(i18n::text(locale, "home.no_simulated_connection"))
                            .size(12.0)
                            .color(Color32::from_rgb(158, 177, 200)),
                    );
                    ui.add_space(36.0);
                }
            });
            Self::card(&mut cols[1], |ui| {
                ui.label(
                    egui::RichText::new(i18n::text(locale, "home.controller_status"))
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(155, 176, 202)),
                );
                ui.add_space(16.0);
                match presentation {
                    ControllerPresentation::Visible {
                        model, demo: true, ..
                    } => {
                        ui.label(
                            egui::RichText::new(i18n::text(locale, "home.demo"))
                                .size(18.0)
                                .strong()
                                .color(Color32::from_rgb(82, 171, 255)),
                        );
                        ui.label(i18n::interpolate(
                            locale,
                            "home.demo_preview",
                            &[
                                ("model", model.display_name().to_owned()),
                                ("console", model.console_name().to_owned()),
                            ],
                        ));
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(i18n::text(locale, "home.demo_disclaimer"))
                                .size(12.0)
                                .color(Color32::from_rgb(160, 180, 203)),
                        );
                    }
                    ControllerPresentation::Visible {
                        model,
                        transport,
                        demo: false,
                    } => {
                        ui.label(
                            egui::RichText::new(i18n::text(locale, "home.connected"))
                                .size(18.0)
                                .strong()
                                .color(Color32::from_rgb(67, 218, 180)),
                        );
                        ui.label(i18n::interpolate(
                            locale,
                            "home.transport_line",
                            &[
                                ("model", model.display_name().to_owned()),
                                (
                                    "transport",
                                    transport
                                        .map_or("HID", ControllerTransport::label)
                                        .to_owned(),
                                ),
                            ],
                        ));
                        ui.label(i18n::interpolate(
                            locale,
                            "home.connection_line",
                            &[
                                ("name", pad.name.clone()),
                                ("connection", pad.connection.clone()),
                            ],
                        ));
                        ui.add_space(8.0);
                        ui.label(i18n::interpolate(
                            locale,
                            "home.console_id",
                            &[("console", model.console_name().to_owned())],
                        ));
                        ui.label(
                            egui::RichText::new(i18n::text(locale, "home.device_detected"))
                                .size(12.0)
                                .color(Color32::from_rgb(160, 180, 203)),
                        );
                    }
                    ControllerPresentation::Waiting => {
                        ui.label(
                            egui::RichText::new(i18n::text(locale, "home.disconnected"))
                                .size(18.0)
                                .strong()
                                .color(Color32::from_rgb(230, 174, 93)),
                        );
                        ui.label(i18n::text(locale, "home.auto_update"));
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(i18n::text(locale, "home.waiting_physical"))
                                .size(12.0)
                                .color(Color32::from_rgb(160, 180, 203)),
                        );
                    }
                }
                ui.add_space(16.0);
                ui.separator();
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(i18n::text(locale, "home.active_profile"))
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(155, 176, 202)),
                );
                ui.label(
                    egui::RichText::new(
                        &self.profiles[self.selected.min(self.profiles.len() - 1)].name,
                    )
                    .size(17.0)
                    .strong(),
                );
                ui.label(i18n::text(locale, "home.virtual_output"));
                if matches!(
                    presentation,
                    ControllerPresentation::Visible {
                        model: ControllerModel::DualSense,
                        demo: false,
                        ..
                    }
                ) {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(i18n::text(
                            locale,
                            "home.dualsense_output_unavailable",
                        ))
                        .size(12.0)
                        .color(Color32::from_rgb(230, 174, 93)),
                    );
                }
            });
        });
        ui.add_space(14.0);
        ui.columns(2, |cols| {
            Self::card(&mut cols[0], |ui| {
                ui.label(
                    egui::RichText::new(i18n::text(locale, "home.sticks"))
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(155, 176, 202)),
                );
                ui.add_space(10.0);
                if pad.physical {
                    ui.horizontal(|ui| {
                        stick_meter(
                            ui,
                            &i18n::text(locale, "home.left"),
                            pad.sticks[0],
                            pad.sticks[1],
                        );
                        ui.add_space(16.0);
                        stick_meter(
                            ui,
                            &i18n::text(locale, "home.right"),
                            pad.sticks[2],
                            pad.sticks[3],
                        );
                    });
                } else {
                    ui.label(i18n::text(locale, "home.live_data_physical_only"));
                }
            });
            Self::card(&mut cols[1], |ui| {
                ui.label(
                    egui::RichText::new(i18n::text(locale, "home.activity"))
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(155, 176, 202)),
                );
                ui.add_space(12.0);
                if pad.physical {
                    meter(ui, "L2", pad.triggers[0]);
                    ui.add_space(10.0);
                    meter(ui, "R2", pad.triggers[1]);
                    ui.add_space(10.0);
                    ui.label(i18n::interpolate(
                        locale,
                        "home.active_buttons",
                        &[("bits", format!("{:024b}", pad.buttons & 0x00ff_ffff))],
                    ));
                } else {
                    ui.label(i18n::text(locale, "home.waiting_real_data"));
                }
                ui.add_space(9.0);
                ui.label(
                    egui::RichText::new(self.tr_dynamic(&self.monitor_status))
                        .size(11.0)
                        .color(Color32::from_rgb(155, 176, 202)),
                );
            });
        });
    }

    fn _monitor_page(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        self.draw_header(
            ui,
            "Controller",
            "Estado do controle e leituras em tempo real",
        );
        let pad = self.primary_pad();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            Self::card(ui, |ui| {
                ui.label(
                    egui::RichText::new("CONTROLLER")
                        .size(10.0)
                        .strong()
                        .color(Color32::from_rgb(130, 152, 176)),
                );
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(if pad.name.is_empty() {
                        "Nenhum controle"
                    } else {
                        &pad.name
                    })
                    .size(17.0)
                    .strong()
                    .color(Color32::WHITE),
                );
                ui.label(
                    egui::RichText::new(if pad.connection.is_empty() {
                        "USB ou Bluetooth · Sony"
                    } else {
                        &pad.connection
                    })
                    .size(12.0)
                    .color(Color32::from_rgb(151, 170, 192)),
                );
                ui.add_space(11.0);
                ui.label(
                    egui::RichText::new(if self.pads.is_empty() {
                        "Conecte um DualShock 4 ou DualSense"
                    } else {
                        "Entrada recebida via hidraw"
                    })
                    .size(12.0)
                    .color(Color32::from_rgb(72, 215, 182)),
                );
            });
            Self::card(ui, |ui| {
                ui.label(
                    egui::RichText::new("CONTROLLER EMULATION")
                        .size(10.0)
                        .strong()
                        .color(Color32::from_rgb(130, 152, 176)),
                );
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        &self.profiles[self.selected.min(self.profiles.len() - 1)].name,
                    )
                    .size(18.0)
                    .strong()
                    .color(Color32::WHITE),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "Xbox 360 · Zona morta {:.0}% · Sensibilidade {:.0}%",
                        self.current().left_deadzone * 100.0,
                        self.current().sensitivity * 100.0
                    ))
                    .size(12.0)
                    .color(Color32::from_rgb(151, 170, 192)),
                );
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("Salve ou exporte para manter suas alterações")
                        .size(11.0)
                        .color(Color32::from_rgb(130, 152, 176)),
                );
            });
        });
        ui.add_space(14.0);
        ui.columns(2, |cols| {
            Self::card(&mut cols[0], |ui| {
                ui.label(
                    egui::RichText::new("ANALÓGICOS")
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(151, 170, 192)),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    stick_meter(ui, "ESQUERDO", pad.sticks[0], pad.sticks[1]);
                    ui.add_space(16.0);
                    stick_meter(ui, "DIREITO", pad.sticks[2], pad.sticks[3]);
                });
            });
            Self::card(&mut cols[1], |ui| {
                ui.label(
                    egui::RichText::new("GATILHOS")
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(151, 170, 192)),
                );
                ui.add_space(12.0);
                meter(ui, "L2", pad.triggers[0]);
                ui.add_space(12.0);
                meter(ui, "R2", pad.triggers[1]);
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(i18n::interpolate(
                        locale,
                        "home.active_buttons",
                        &[("bits", format!("{:024b}", pad.buttons & 0x00ff_ffff))],
                    ))
                    .monospace()
                    .size(11.0)
                    .color(Color32::from_rgb(157, 177, 197)),
                );
            });
        });
        ui.add_space(14.0);
        ui.columns(2, |cols| {
            Self::card(&mut cols[0], |ui| {
                ui.label(
                    egui::RichText::new("MOVIMENTO E SENSORES")
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(151, 170, 192)),
                );
                ui.add_space(9.0);
                if pad.has_motion {
                    ui.label(i18n::interpolate(
                        locale,
                        "home.gyro",
                        &[
                            ("x", format!("{:+.2}", pad.gyro[0])),
                            ("y", format!("{:+.2}", pad.gyro[1])),
                            ("z", format!("{:+.2}", pad.gyro[2])),
                        ],
                    ));
                    ui.add_space(4.0);
                    ui.label(i18n::interpolate(
                        locale,
                        "home.accel",
                        &[
                            ("x", format!("{:+.2}", pad.accel[0])),
                            ("y", format!("{:+.2}", pad.accel[1])),
                            ("z", format!("{:+.2}", pad.accel[2])),
                        ],
                    ));
                } else {
                    ui.label(
                        egui::RichText::new(i18n::text(locale, "home.wait_sensors"))
                            .color(Color32::from_rgb(145, 164, 186)),
                    );
                    ui.add_space(5.0);
                    ui.label(
                        egui::RichText::new(i18n::text(locale, "home.bluetooth_report_variants"))
                            .size(11.0)
                            .color(Color32::from_rgb(119, 142, 166)),
                    );
                }
            });
            Self::card(&mut cols[1], |ui| {
                ui.label(
                    egui::RichText::new(i18n::text(locale, "home.game_output"))
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(151, 170, 192)),
                );
                ui.add_space(9.0);
                let output_label = if self.monitor_status.contains("Saída virtual indisponível") {
                    i18n::text(locale, "home.uinput_unavailable")
                } else {
                    i18n::text(locale, "home.virtual_gamepad")
                };
                ui.label(
                    egui::RichText::new(output_label)
                        .strong()
                        .color(Color32::from_rgb(235, 182, 101)),
                );
                ui.label(
                    egui::RichText::new(i18n::text(locale, "home.game_compatibility"))
                        .size(12.0)
                        .color(Color32::from_rgb(173, 189, 208)),
                );
            });
        });
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new(self.tr_dynamic(&self.monitor_status))
                .size(11.0)
                .color(Color32::from_rgb(128, 150, 173)),
        );
    }

    fn profiles_page(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        self.draw_header(ui, "page.profiles", "page.profiles_subtitle");
        Self::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(i18n::text(locale, "profiles.selected"));
                egui::ComboBox::from_id_salt("profile-list")
                    .selected_text(&self.profiles[self.selected.min(self.profiles.len() - 1)].name)
                    .show_ui(ui, |ui| {
                        for (i, profile) in self.profiles.iter().enumerate() {
                            if ui
                                .selectable_label(self.selected == i, &profile.name)
                                .clicked()
                            {
                                self.selected = i;
                                profile::save_active_name(&self.profiles[i].name);
                            }
                        }
                    });
                if ui.button(i18n::text(locale, "profiles.new")).clicked() {
                    let mut number = self.profiles.len() + 1;
                    let name = loop {
                        let candidate = i18n::interpolate(
                            locale,
                            "profiles.default_name",
                            &[("number", number.to_string())],
                        );
                        if !self.profiles.iter().any(|p| p.name == candidate) {
                            break candidate;
                        }
                        number += 1;
                    };
                    let mut p = Profile::default();
                    p.name = name;
                    self.profiles.push(p);
                    self.selected = self.profiles.len() - 1;
                    profile::save_active_name(&self.profiles[self.selected].name);
                }
                if ui.button(i18n::text(locale, "profiles.save")).clicked() {
                    self.save_current();
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(i18n::text(locale, "profiles.name"));
                ui.text_edit_singleline(&mut self.current().name);
            });
            ui.add_space(14.0);
            ui.label(egui::RichText::new(i18n::text(locale, "profiles.import_export")).strong());
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.io_path)
                        .hint_text(i18n::text(locale, "profiles.path_hint"))
                        .desired_width(420.0),
                );
                if ui.button(i18n::text(locale, "profiles.import")).clicked() {
                    match profile::import(&self.io_path) {
                        Ok(p) => {
                            self.profiles.push(p);
                            self.selected = self.profiles.len() - 1;
                            profile::save_active_name(&self.profiles[self.selected].name);
                            self.notice = i18n::text(locale, "profiles.imported");
                        }
                        Err(e) => self.notice = i18n::dynamic_text(self.locale, &e),
                    }
                }
                if ui.button(i18n::text(locale, "profiles.export")).clicked() {
                    let path = self.io_path.clone();
                    let profile = self.current().clone();
                    match profile::export(&profile, &path) {
                        Ok(()) => self.notice = i18n::text(locale, "profiles.exported"),
                        Err(e) => self.notice = i18n::dynamic_text(self.locale, &e),
                    }
                }
            });
        });
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new(self.tr_dynamic(&self.notice))
                .size(12.0)
                .color(Color32::from_rgb(142, 171, 194)),
        );
    }

    fn virtual_gamepad_page(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        self.draw_header(ui, "mapping.title", "mapping.subtitle");
        Self::card(ui, |ui| {
            egui::Grid::new("mapping_grid")
                .num_columns(2)
                .spacing([42.0, 10.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(i18n::text(locale, "mapping.control"))
                            .strong()
                            .color(Color32::from_rgb(147, 167, 190)),
                    );
                    ui.label(
                        egui::RichText::new(i18n::text(locale, "mapping.action"))
                            .strong()
                            .color(Color32::from_rgb(147, 167, 190)),
                    );
                    ui.end_row();
                    let actions = [
                        "Manter",
                        "A",
                        "B",
                        "X",
                        "Y",
                        "LB",
                        "RB",
                        "LT",
                        "RT",
                        "Voltar",
                        "Menu",
                        "Desativado",
                    ];
                    for mapping in &mut self.current().mappings {
                        ui.label(&mapping.control);
                        egui::ComboBox::from_id_salt(format!("mapping-{}", mapping.control))
                            .selected_text(&mapping.action)
                            .show_ui(ui, |ui| {
                                for action in actions {
                                    ui.selectable_value(
                                        &mut mapping.action,
                                        action.to_string(),
                                        match action {
                                            "Manter" => i18n::text(locale, "mapping.keep"),
                                            "Voltar" => i18n::text(locale, "mapping.back"),
                                            "Menu" => i18n::text(locale, "mapping.menu"),
                                            "Desativado" => i18n::text(locale, "mapping.disabled"),
                                            _ => action.to_owned(),
                                        },
                                    );
                                }
                            });
                        ui.end_row();
                    }
                });
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(i18n::text(locale, "mapping.uinput_note"))
                    .size(12.0)
                    .color(Color32::from_rgb(228, 177, 100)),
            );
        });
        ui.add_space(10.0);
        if ui.button(i18n::text(locale, "profiles.save")).clicked() {
            self.save_current();
        }
    }

    fn lighting_page(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        self.draw_header(ui, "lighting.title", "lighting.subtitle");
        let pad = self.primary_pad();
        let mut test_pressed = false;
        let mut stop_clicked = false;
        Self::card(ui, |ui| {
            ui.label(
                egui::RichText::new(i18n::text(locale, "lighting.lightbar"))
                    .strong()
                    .color(Color32::from_rgb(150, 171, 195)),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let profile = self.current();
                let changed = ui.checkbox(
                    &mut profile.rainbow_enabled,
                    i18n::text(locale, "lighting.rainbow"),
                ).changed();
                ui.add_enabled(
                    profile.rainbow_enabled,
                    egui::Slider::new(
                        &mut profile.rainbow_speed,
                        RAINBOW_SPEED_MIN..=RAINBOW_SPEED_MAX,
                    )
                    .text(i18n::text(locale, "lighting.speed"))
                    .custom_formatter(|n, _| format!("{n:.2}")),
                );
                if changed {
                    self.rainbow_paused = false;
                }
            });
            ui.horizontal(|ui| {
                ui.label(i18n::text(locale, "lighting.manual_color"));
                for (i, name) in ["R", "G", "B"].iter().enumerate() {
                    ui.add(egui::Slider::new(&mut self.current().lightbar[i], 0..=255).text(*name));
                }
                let profile = self.current();
                let manual = profile.lightbar;
                let enabled = profile.rainbow_enabled;
                let c = lightbar_output(
                    manual,
                    enabled.then(|| self.rainbow_animation.color()),
                );
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                ui.painter().circle_filled(
                    rect.center(),
                    12.0,
                    Color32::from_rgb(c[0], c[1], c[2]),
                );
            });
            ui.add_space(16.0);
            ui.label(
                egui::RichText::new(i18n::text(locale, "lighting.rumble"))
                    .strong()
                    .color(Color32::from_rgb(150, 171, 195)),
            );
            ui.add_space(8.0);
            ui.add(
                egui::Slider::new(&mut self.current().rumble, 0.0..=1.0)
                    .text(i18n::text(locale, "lighting.master_intensity"))
                    .custom_formatter(|n, _| format!("{:.0}%", n * 100.0)),
            );
            ui.add(
                egui::Slider::new(&mut self.current().rumble_small, 0.0..=1.0)
                    .text(i18n::text(locale, "lighting.small_motor"))
                    .custom_formatter(|n, _| format!("{:.0}%", n * 100.0)),
            );
            ui.add(
                egui::Slider::new(&mut self.current().rumble_large, 0.0..=1.0)
                    .text(i18n::text(locale, "lighting.large_motor"))
                    .custom_formatter(|n, _| format!("{:.0}%", n * 100.0)),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                test_pressed = ui
                    .add_sized(
                        [200.0, 40.0],
                        egui::Button::new(i18n::text(locale, "lighting.test"))
                            .sense(Sense::click_and_drag()),
                    )
                    .is_pointer_button_down_on();
                if ui.button(i18n::text(locale, "lighting.stop")).clicked() {
                    stop_clicked = true;
                }
            });
            ui.label(
                egui::RichText::new(i18n::text(locale, "lighting.test_hint"))
                    .size(12.0)
                    .color(Color32::from_rgb(155, 175, 198)),
            );
            ui.add_space(8.0);
            if self.demo_model.is_some() {
                ui.label(
                    egui::RichText::new(i18n::text(locale, "lighting.demo_note"))
                        .color(Color32::from_rgb(80, 169, 255)),
                );
            } else if !pad.physical {
                ui.label(
                    egui::RichText::new(i18n::text(locale, "lighting.no_physical"))
                        .color(Color32::from_rgb(230, 174, 93)),
                );
            } else if pad.model != Some(ControllerModel::DualShock4)
                || !matches!(
                    pad.transport,
                    Some(ControllerTransport::Usb | ControllerTransport::Bluetooth)
                )
            {
                ui.label(
                    egui::RichText::new(i18n::text(locale, "lighting.output_limit"))
                        .color(Color32::from_rgb(230, 174, 93)),
                );
            } else {
                ui.label(
                    egui::RichText::new(i18n::text(locale, "lighting.output_ready"))
                        .color(Color32::from_rgb(155, 175, 198)),
                );
            }
        });
        if stop_clicked {
            self.rumble_button_held = false;
            self.rumble_test_requested.store(false, Ordering::Release);
        } else {
            self.rumble_button_held = test_pressed && self.demo_model.is_none();
            self.rumble_test_requested
                .store(self.rumble_button_held, Ordering::Release);
        }
        ui.add_space(10.0);
        if ui.button(i18n::text(locale, "lighting.save")).clicked() {
            self.save_current();
        }
    }

    fn about_page(&self, ui: &mut egui::Ui) {
        let locale = self.locale;
        self.draw_header(ui, "about.title", "about.description");
        Self::card(ui, |ui| {
            ui.label(egui::RichText::new(i18n::text(locale, "about.author")).strong());
            ui.label("N3m3515");
            ui.add_space(12.0);
            ui.label(egui::RichText::new(i18n::text(locale, "about.github_label")).strong());
            ui.hyperlink("https://github.com/n3m351S/dualpad-linux");
        });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        self.draw_header(ui, "settings.title", "settings.subtitle");
        let locale = self.locale;
        let pad = self.primary_pad();
        Self::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(i18n::text(locale, "settings.language"));
                let mut selected_locale = locale;
                egui::ComboBox::from_id_salt("language-selection")
                    .selected_text(selected_locale.label())
                    .show_ui(ui, |ui| {
                        for option in Locale::ALL {
                            ui.selectable_value(&mut selected_locale, option, option.label());
                        }
                    });
                if selected_locale != locale {
                    self.locale = selected_locale;
                    let save_result = self
                        .locale_path
                        .as_deref()
                        .ok_or_else(|| i18n::text(selected_locale, "notice.preference_path_error"))
                        .and_then(|path| i18n::save_locale(path, selected_locale));
                    self.notice = match save_result {
                        Ok(()) => i18n::text(selected_locale, "notice.language_saved"),
                        Err(error) => i18n::interpolate(
                            selected_locale,
                            "notice.language_save_failed",
                            &[("error", i18n::dynamic_text(selected_locale, &error))],
                        ),
                    };
                }
            });
            ui.label(
                egui::RichText::new(i18n::text(self.locale, "settings.language_note"))
                    .size(11.0)
                    .color(Color32::from_rgb(130, 152, 176)),
            );
            if self.notice.starts_with("Idioma salvo")
                || self.notice.starts_with("Language saved")
                || self.notice.starts_with("Idioma guardado")
                || self.notice.contains("salvar o idioma")
                || self.notice.contains("save language")
                || self.notice.contains("guardar el idioma")
            {
                ui.label(
                    egui::RichText::new(self.tr_dynamic(&self.notice))
                        .size(11.0)
                        .color(Color32::from_rgb(142, 171, 194)),
                );
            }
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(i18n::text(locale, "settings.tray"))
                    .strong()
                    .color(Color32::from_rgb(150, 171, 195)),
            );
            ui.add_space(8.0);
            if ui
                .checkbox(
                    &mut self.tray_preferences.minimize_on_close,
                    i18n::text(locale, "settings.minimize_on_close"),
                )
                .changed()
            {
                self.save_tray_preferences();
            }
            if ui
                .checkbox(
                    &mut self.tray_preferences.minimize_to_tray,
                    i18n::text(locale, "settings.minimize_to_tray"),
                )
                .changed()
            {
                self.save_tray_preferences();
                let _ = tray::set_autostart(
                    self.tray_preferences.start_with_system,
                    self.tray_preferences.start_minimized,
                );
            }
            if ui
                .checkbox(
                    &mut self.tray_preferences.start_with_system,
                    i18n::text(locale, "settings.start_with_system"),
                )
                .changed()
            {
                self.save_tray_preferences();
                if let Err(error) = tray::set_autostart(
                    self.tray_preferences.start_with_system,
                    self.tray_preferences.start_minimized,
                ) {
                    self.notice = i18n::dynamic_text(self.locale, &error);
                }
            }
            if ui
                .checkbox(
                    &mut self.tray_preferences.start_minimized,
                    i18n::text(locale, "settings.start_minimized"),
                )
                .changed()
            {
                self.save_tray_preferences();
                if self.tray_preferences.start_with_system {
                    if let Err(error) =
                        tray::set_autostart(true, self.tray_preferences.start_minimized)
                    {
                        self.notice = i18n::dynamic_text(self.locale, &error);
                    }
                }
            }
            ui.label(
                egui::RichText::new(i18n::text(locale, "settings.tray_note"))
                    .size(11.0)
                    .color(Color32::from_rgb(130, 152, 176)),
            );
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(i18n::text(locale, "settings.deadzones"))
                    .strong()
                    .color(Color32::from_rgb(150, 171, 195)),
            );
            ui.add_space(10.0);
            ui.add(
                egui::Slider::new(&mut self.current().left_deadzone, 0.0..=0.4)
                    .text(i18n::text(locale, "settings.left_stick"))
                    .suffix(" %")
                    .custom_formatter(|n, _| format!("{:.0}%", n * 100.0)),
            );
            ui.add(
                egui::Slider::new(&mut self.current().right_deadzone, 0.0..=0.4)
                    .text(i18n::text(locale, "settings.right_stick"))
                    .custom_formatter(|n, _| format!("{:.0}%", n * 100.0)),
            );
            ui.add_space(14.0);
            ui.label(
                egui::RichText::new(i18n::text(locale, "settings.sensitivity_curve"))
                    .strong()
                    .color(Color32::from_rgb(150, 171, 195)),
            );
            ui.add_space(10.0);
            ui.add(
                egui::Slider::new(&mut self.current().sensitivity, 0.2..=2.0)
                    .text(i18n::text(locale, "settings.sensitivity"))
                    .custom_formatter(|n, _| format!("{:.0}%", n * 100.0)),
            );
            ui.add(
                egui::Slider::new(&mut self.current().curve, 0.5..=2.5)
                    .text(i18n::text(locale, "settings.curve"))
                    .custom_formatter(|n, _| format!("{:.2}×", n)),
            );
            ui.add_space(14.0);
            let p = self.current();
            let left = profile::apply_stick(
                pad.sticks[0],
                pad.sticks[1],
                p.left_deadzone,
                p.sensitivity,
                p.curve,
            );
            let right = profile::apply_stick(
                pad.sticks[2],
                pad.sticks[3],
                p.right_deadzone,
                p.sensitivity,
                p.curve,
            );
            ui.label(i18n::interpolate(
                locale,
                "settings.adjusted_output",
                &[
                    ("lx", format!("{:+.2}", left.0)),
                    ("ly", format!("{:+.2}", left.1)),
                    ("rx", format!("{:+.2}", right.0)),
                    ("ry", format!("{:+.2}", right.1)),
                ],
            ));
        });
        ui.add_space(14.0);
        Self::card(ui, |ui| {
            ui.label(
                egui::RichText::new(i18n::text(locale, "settings.demo"))
                    .strong()
                    .color(Color32::from_rgb(150, 171, 195)),
            );
            ui.add_space(8.0);
            ui.label(i18n::text(locale, "settings.demo_description"));
            ui.add_space(8.0);
            let mut selected_demo = self.demo_model;
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(
                    &mut selected_demo,
                    None,
                    i18n::text(locale, "settings.demo_off"),
                );
                ui.selectable_value(
                    &mut selected_demo,
                    Some(ControllerModel::DualShock4),
                    "DualShock 4",
                );
                ui.selectable_value(
                    &mut selected_demo,
                    Some(ControllerModel::DualSense),
                    "DualSense",
                );
            });
            if selected_demo != self.demo_model {
                self.demo_model = selected_demo;
                self.demo_mode_enabled
                    .store(selected_demo.is_some(), Ordering::Release);
                self.rumble_test_requested.store(false, Ordering::Release);
                self.rumble_button_held = false;
            }
            if self.demo_model.is_some() {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(i18n::text(locale, "settings.demo_badge"))
                        .strong()
                        .color(Color32::from_rgb(80, 169, 255)),
                );
            }
        });
        ui.add_space(14.0);
        if ui
            .button(i18n::text(self.locale, "settings.save"))
            .clicked()
        {
            self.save_current();
        }
    }

    fn _device_page(&mut self, ui: &mut egui::Ui) {
        self.draw_header(ui, "Dispositivo", "Conexão HID e detalhes do controle");
        Self::card(ui, |ui| {
            if self.pads.is_empty() {
                ui.label(
                    egui::RichText::new("Nenhum controle compatível foi encontrado.")
                        .size(16.0)
                        .strong(),
                );
                ui.add_space(8.0);
                ui.label("Compatíveis nesta versão: DualShock 4 (USB/Bluetooth) e DualSense (USB/Bluetooth), com permissões hidraw adequadas.");
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "Se não aparecer, verifique a conexão e as regras udev do CachyOS.",
                    )
                    .color(Color32::from_rgb(224, 176, 97)),
                );
            } else {
                for pad in &self.pads {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("●").color(Color32::from_rgb(73, 220, 184)));
                        ui.label(egui::RichText::new(&pad.name).strong());
                        ui.label(&pad.connection);
                    });
                }
            }
            ui.add_space(15.0);
            ui.label(
                egui::RichText::new(self.tr_dynamic(&self.monitor_status))
                    .size(12.0)
                    .color(Color32::from_rgb(228, 177, 100)),
            );
            ui.add_space(8.0);
            ui.label(egui::RichText::new("A busca consulta IDs Sony via hidapi. Bluetooth e dados de movimento dependem do formato de relatório e das permissões do dispositivo.").size(12.0).color(Color32::from_rgb(147, 166, 188)));
        });
    }

    fn save_tray_preferences(&mut self) {
        if let Some(path) = self.tray_path.as_deref() {
            if let Err(error) = tray::save_preferences(path, self.tray_preferences) {
                self.notice = i18n::dynamic_text(self.locale, &error);
            }
        }
    }

    fn save_current(&mut self) {
        match profile::save(self.current()) {
            Ok(path) => {
                profile::save_active_name(&self.current().name);
                self.notice = i18n::interpolate(
                    self.locale,
                    "notice.profile_saved",
                    &[("path", path.display().to_string())],
                );
            }
            Err(e) => self.notice = i18n::dynamic_text(self.locale, &e),
        }
    }

    fn save_self_test(&mut self, path: &PathBuf) {
        #[derive(Serialize)]
        struct Step {
            step: &'static str,
            passed: bool,
            detail: String,
        }
        #[derive(Serialize)]
        struct ResultFile {
            version: u8,
            steps: Vec<Step>,
        }
        let file = ResultFile {
            version: 1,
            steps: vec![
                Step {
                    step: "move",
                    passed: self.simulated_frames > 0,
                    detail: format!(
                        "{} amostras de entrada simuladas e processadas pelo filtro de analógico",
                        self.simulated_frames
                    ),
                },
                Step {
                    step: "act",
                    passed: self.action_frames > 0,
                    detail: format!(
                        "{} ações simuladas; {} controle(s), {} com pacote; {}",
                        self.action_frames,
                        self.pads.len(),
                        self.pads.iter().filter(|pad| pad.received_report).count(),
                        self.monitor_status
                    ),
                },
                Step {
                    step: "hud",
                    passed: self.hud_drawn,
                    detail: "painel, estado do controle e métricas desenhados pela interface"
                        .into(),
                },
            ],
        };
        let result = std::fs::create_dir_all(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new(".")),
        )
        .and_then(|_| {
            let bytes = serde_json::to_vec_pretty(&file).map_err(std::io::Error::other)?;
            std::fs::write(path, bytes)
        });
        if let Err(e) = result {
            self.notice = format!("Falha ao salvar autoteste: {e}");
        }
    }
}

fn apply_latest_snapshots(
    receiver: &Receiver<MonitorSnapshot>,
    pads: &mut Vec<PadState>,
    monitor_status: &mut String,
) {
    while let Ok(snapshot) = receiver.try_recv() {
        *pads = snapshot.pads;
        *monitor_status = snapshot.status;
    }
}

impl eframe::App for ControlApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.tr("app.title")));
        self.frames += 1;
        if self.frames == 1 && self.startup_hidden {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        if let Some(tray) = self.tray.as_ref() {
            match tray.poll_action() {
                Some(TrayAction::Open) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                Some(TrayAction::Quit) => {
                    self.quit_application(ctx);
                }
                None => {}
            }
        }

        if !self.shutdown_requested.load(Ordering::Acquire)
            && ctx.input(|input| input.viewport().close_requested())
            && self.tray_preferences.minimize_on_close
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if ctx.input(|input| input.viewport().minimized.unwrap_or(false))
            && self.tray_preferences.minimize_to_tray
        {
            // Clear the X11 minimized state before hiding so KDE does not keep
            // the hidden window in its normal task manager list.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        let was_connected = !self.pads.is_empty();
        apply_latest_snapshots(&self.receiver, &mut self.pads, &mut self.monitor_status);
        if rainbow_should_stop(was_connected, !self.pads.is_empty()) {
            self.rainbow_paused = true;
        } else if !was_connected && !self.pads.is_empty() {
            self.rainbow_paused = false;
        }
        if self.rumble_button_held
            && !ctx.input(|input| input.pointer.button_down(egui::PointerButton::Primary))
        {
            self.rumble_button_held = false;
            self.rumble_test_requested.store(false, Ordering::Release);
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.rainbow_last_tick).as_secs_f32();
        self.rainbow_last_tick = now;
        let mut current_profile = self
            .profiles
            .get(self.selected)
            .cloned()
            .unwrap_or_default();
        let rainbow_color = self.rainbow_animation.frame(
            current_profile.rainbow_enabled && !self.rainbow_paused,
            elapsed,
            current_profile.rainbow_speed,
        );
        current_profile.lightbar = lightbar_output(current_profile.lightbar, rainbow_color);
        match self.active_profile.write() {
            Ok(mut active) => *active = current_profile,
            Err(_) => {
                self.notice =
                    "Não foi possível compartilhar o perfil com a saída de controle.".into()
            }
        }

        if let Some(path) = self.screenshot.clone() {
            if let Some(image) = ctx.input(|i| {
                i.raw.events.iter().find_map(|e| {
                    if let Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            }) {
                let bytes: Vec<u8> = image
                    .pixels
                    .iter()
                    .flat_map(|pixel| pixel.to_srgba_unmultiplied())
                    .collect();
                if let Err(e) = std::fs::create_dir_all(
                    path.parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(std::path::Path::new(".")),
                )
                .and_then(|_| {
                    image_crate_save(&path, &bytes, image.size[0] as u32, image.size[1] as u32)
                }) {
                    self.notice = format!("Falha ao salvar captura: {e}");
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                self.screenshot = None;
            } else if self.frames >= 120 && !self.screenshot_sent {
                self.screenshot_sent = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
        }

        if let Some(path) = self.self_test.clone() {
            if self.started.elapsed() < Duration::from_secs(2) {
                let t = self.started.elapsed().as_millis() / 30;
                let x = ((t % 20) as f32 / 10.0 - 1.0) * 0.62;
                let out = profile::apply_stick(
                    x,
                    0.25,
                    self.current().left_deadzone,
                    self.current().sensitivity,
                    self.current().curve,
                );
                if out.0.abs() > 0.0 {
                    self.simulated_frames += 1;
                }
                if t % 3 == 0 {
                    self.action_frames += 1;
                }
            } else {
                self.save_self_test(&path);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                self.self_test = None;
            }
        }

        self.draw_topbar(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(8, 15, 29))
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 16,
                        bottom: 12,
                    }),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        match self.page {
                            Page::Home => self.home_page(ui),
                            Page::Profiles => self.profiles_page(ui),
                            Page::Lighting => self.lighting_page(ui),
                            Page::VirtualGamepad => self.virtual_gamepad_page(ui),
                            Page::Settings => self.settings_page(ui),
                            Page::About => self.about_page(ui),
                        }
                        self.hud_drawn = true;
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(UI_REPAINT_INTERVAL_MS));
    }
}

impl Drop for ControlApp {
    fn drop(&mut self) {
        self.rumble_test_requested.store(false, Ordering::Release);
        if let Some(profile) = self.profiles.get(self.selected).cloned() {
            if let Ok(mut active) = self.active_profile.write() {
                *active = profile;
            }
        }
        self.shutdown_requested.store(true, Ordering::Release);
        if let Some(thread) = self.monitor_thread.take() {
            if thread.join().is_err() {
                eprintln!("A thread de monitoramento do controle terminou com erro.");
            }
        }
    }
}

fn image_crate_save(
    path: &std::path::Path,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> std::io::Result<()> {
    image::save_buffer(path, rgba, width, height, image::ColorType::Rgba8)
        .map_err(|e| std::io::Error::other(e.to_string()))
}

fn draw_dualpad_mark(ui: &egui::Ui, rect: Rect) {
    let painter = ui.painter();
    let shell = Color32::from_rgb(13, 31, 52);
    let border = Color32::from_rgb(43, 81, 112);
    let mint = Color32::from_rgb(76, 222, 199);
    painter.rect_filled(rect, CornerRadius::same(8), shell);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );

    let center = rect.center();
    let dpad_center = center + Vec2::new(-9.0, 0.0);
    painter.rect_filled(
        Rect::from_center_size(dpad_center, Vec2::new(11.0, 3.2)),
        1.0,
        mint,
    );
    painter.rect_filled(
        Rect::from_center_size(dpad_center, Vec2::new(3.2, 11.0)),
        1.0,
        mint,
    );

    painter.line_segment(
        [center + Vec2::new(-1.0, 0.0), center + Vec2::new(3.0, 0.0)],
        Stroke::new(1.5_f32, Color32::from_rgb(67, 112, 145)),
    );
    for (offset, color) in [
        (Vec2::new(8.0, -4.0), Color32::from_rgb(95, 179, 255)),
        (Vec2::new(12.0, 0.0), Color32::from_rgb(255, 118, 145)),
        (Vec2::new(8.0, 4.0), Color32::from_rgb(101, 221, 174)),
        (Vec2::new(4.0, 0.0), Color32::from_rgb(244, 195, 94)),
    ] {
        painter.circle_filled(center + offset, 1.6, color);
    }
}

fn controller_art(ui: &mut egui::Ui, model: ControllerModel) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(410.0, 205.0), Sense::hover());
    let painter = ui.painter();
    let center = rect.center();
    let is_dualsense = model == ControllerModel::DualSense;
    let shell = if is_dualsense {
        Color32::from_rgb(219, 228, 239)
    } else {
        Color32::from_rgb(31, 39, 54)
    };
    let edge = if is_dualsense {
        Color32::from_rgb(128, 150, 178)
    } else {
        Color32::from_rgb(77, 95, 119)
    };
    for side in [-1.0_f32, 1.0] {
        painter.circle_filled(
            Pos2::new(center.x + side * 79.0, center.y + 24.0),
            49.0,
            shell,
        );
        painter.circle_stroke(
            Pos2::new(center.x + side * 79.0, center.y + 24.0),
            49.0,
            Stroke::new(2.0_f32, edge),
        );
    }
    let body = Rect::from_center_size(center, Vec2::new(230.0, 116.0));
    painter.rect_filled(body, CornerRadius::same(40), shell);
    painter.rect_stroke(
        body,
        CornerRadius::same(40),
        Stroke::new(2.0_f32, edge),
        egui::StrokeKind::Inside,
    );
    let detail = if is_dualsense {
        Color32::from_rgb(54, 68, 87)
    } else {
        Color32::from_rgb(174, 190, 211)
    };
    for x in [-42.0_f32, 42.0] {
        painter.circle_filled(Pos2::new(center.x + x, center.y + 19.0), 18.0, detail);
        painter.circle_filled(
            Pos2::new(center.x + x, center.y + 19.0),
            11.0,
            Color32::from_rgb(13, 22, 38),
        );
    }
    painter.rect_filled(
        Rect::from_center_size(center + Vec2::new(-77.0, -5.0), Vec2::new(34.0, 9.0)),
        2.0,
        detail,
    );
    painter.rect_filled(
        Rect::from_center_size(center + Vec2::new(-77.0, -5.0), Vec2::new(9.0, 34.0)),
        2.0,
        detail,
    );
    for (offset, color) in [
        (Vec2::new(75.0, -15.0), Color32::from_rgb(88, 174, 255)),
        (Vec2::new(91.0, 0.0), Color32::from_rgb(255, 116, 145)),
        (Vec2::new(75.0, 15.0), Color32::from_rgb(101, 218, 172)),
        (Vec2::new(59.0, 0.0), Color32::from_rgb(224, 187, 94)),
    ] {
        painter.circle_filled(center + offset, 5.5, color);
    }
    painter.rect_filled(
        Rect::from_center_size(center + Vec2::new(0.0, -47.0), Vec2::new(39.0, 4.0)),
        2.0,
        Color32::from_rgb(57, 153, 255),
    );
}

fn stick_meter(ui: &mut egui::Ui, title: &str, x: f32, y: f32) {
    ui.vertical(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(146.0), Sense::hover());
        let painter = ui.painter();
        let center = rect.center();
        let radius = rect.width() * 0.43;
        painter.circle_filled(center, radius, Color32::from_rgb(17, 26, 39));
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(1.0_f32, Color32::from_rgb(54, 71, 91)),
        );
        painter.circle_stroke(
            center,
            radius * 0.45,
            Stroke::new(1.0_f32, Color32::from_rgb(42, 59, 78)),
        );
        painter.line_segment(
            [
                Pos2::new(center.x - radius, center.y),
                Pos2::new(center.x + radius, center.y),
            ],
            Stroke::new(1.0_f32, Color32::from_rgb(42, 59, 78)),
        );
        painter.line_segment(
            [
                Pos2::new(center.x, center.y - radius),
                Pos2::new(center.x, center.y + radius),
            ],
            Stroke::new(1.0_f32, Color32::from_rgb(42, 59, 78)),
        );
        let point = Pos2::new(
            center.x + x.clamp(-1.0, 1.0) * radius,
            center.y - y.clamp(-1.0, 1.0) * radius,
        );
        painter.circle_filled(point, 6.0, Color32::from_rgb(65, 224, 193));
        ui.label(
            egui::RichText::new(title)
                .size(10.0)
                .strong()
                .color(Color32::from_rgb(145, 164, 186)),
        );
        ui.label(
            egui::RichText::new(format!("X {:+.2}  Y {:+.2}", x, y))
                .monospace()
                .size(11.0)
                .color(Color32::from_rgb(210, 224, 239)),
        );
    });
}

fn meter(ui: &mut egui::Ui, name: &str, value: f32) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(name)
                .strong()
                .color(Color32::from_rgb(196, 211, 227)),
        );
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width() - 35.0, 12.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(16, 25, 38));
        let fill = Rect::from_min_size(
            rect.min,
            Vec2::new(rect.width() * value.clamp(0.0, 1.0), rect.height()),
        );
        ui.painter()
            .rect_filled(fill, CornerRadius::same(6), Color32::from_rgb(64, 210, 181));
        ui.label(format!("{:.0}%", value * 100.0));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_presentation_waits_for_physical_devices_and_switches_models() {
        assert_eq!(
            controller_presentation(&[], None),
            ControllerPresentation::Waiting
        );
        let ds4 = PadState {
            physical: true,
            model: Some(ControllerModel::DualShock4),
            transport: Some(ControllerTransport::Usb),
            ..Default::default()
        };
        assert_eq!(
            controller_presentation(std::slice::from_ref(&ds4), None),
            ControllerPresentation::Visible {
                model: ControllerModel::DualShock4,
                transport: Some(ControllerTransport::Usb),
                demo: false
            }
        );
        let dualsense = PadState {
            model: Some(ControllerModel::DualSense),
            transport: Some(ControllerTransport::Bluetooth),
            ..ds4
        };
        assert!(matches!(
            controller_presentation(&[dualsense], None),
            ControllerPresentation::Visible {
                model: ControllerModel::DualSense,
                transport: Some(ControllerTransport::Bluetooth),
                demo: false
            }
        ));
    }

    #[test]
    fn demo_preview_is_never_reported_as_a_connected_controller() {
        let physical_ds4 = PadState {
            physical: true,
            model: Some(ControllerModel::DualShock4),
            ..Default::default()
        };
        assert_eq!(
            controller_presentation(&[physical_ds4], Some(ControllerModel::DualSense)),
            ControllerPresentation::Visible {
                model: ControllerModel::DualSense,
                transport: None,
                demo: true
            }
        );
        let nonphysical = PadState {
            model: Some(ControllerModel::DualShock4),
            ..Default::default()
        };
        assert_eq!(
            controller_presentation(&[nonphysical], None),
            ControllerPresentation::Waiting
        );
    }

    #[test]
    fn hsv_conversion_covers_primary_and_secondary_colors() {
        assert_eq!(hsv_to_rgb(0.0), [255, 0, 0]);
        assert_eq!(hsv_to_rgb(60.0), [255, 255, 0]);
        assert_eq!(hsv_to_rgb(120.0), [0, 255, 0]);
        assert_eq!(hsv_to_rgb(180.0), [0, 255, 255]);
        assert_eq!(hsv_to_rgb(240.0), [0, 0, 255]);
        assert_eq!(hsv_to_rgb(300.0), [255, 0, 255]);
        assert_eq!(hsv_to_rgb(360.0), [255, 0, 0]);
    }

    #[test]
    fn rainbow_progresses_smoothly_at_adjustable_speed() {
        let mut slow = RainbowAnimation::default();
        let mut fast = RainbowAnimation::default();
        slow.advance(0.25, 0.25);
        fast.advance(0.25, 0.5);

        assert!((slow.hue_degrees - 22.5).abs() < 0.001);
        assert!((fast.hue_degrees - 45.0).abs() < 0.001);
        assert_ne!(slow.color(), fast.color());
        let before_wrap = hsv_to_rgb(359.0);
        let after_wrap = hsv_to_rgb(1.0);
        assert!(before_wrap[1].abs_diff(after_wrap[1]) <= 8);
    }

    #[test]
    fn disabling_rainbow_stops_frames_and_restores_manual_color() {
        let manual = [21, 43, 65];
        let mut animation = RainbowAnimation::default();
        assert!(animation.frame(true, 0.5, 0.5).is_some());
        let stopped_at = animation.hue_degrees;

        assert_eq!(animation.frame(false, 10.0, 1.0), None);
        assert_eq!(animation.hue_degrees, stopped_at);
        assert!(rainbow_should_stop(true, false));
        assert!(!rainbow_should_stop(true, true));
        assert!(!rainbow_should_stop(false, false));
        assert_eq!(lightbar_output(manual, None), manual);
    }

    #[test]
    fn latest_snapshot_replaces_visual_button_state_for_press_and_release() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut pads = Vec::new();
        let mut status = String::new();

        tx.send(MonitorSnapshot {
            pads: vec![PadState {
                buttons: 0x20,
                received_report: true,
                ..Default::default()
            }],
            status: "pressionado".into(),
        })
        .unwrap();
        apply_latest_snapshots(&rx, &mut pads, &mut status);
        assert_eq!(pads[0].buttons & 0x20, 0x20);

        tx.send(MonitorSnapshot {
            pads: vec![PadState {
                buttons: 0,
                received_report: true,
                ..Default::default()
            }],
            status: "liberado".into(),
        })
        .unwrap();
        apply_latest_snapshots(&rx, &mut pads, &mut status);
        assert_eq!(pads[0].buttons & 0x20, 0);
        assert_eq!(status, "liberado");
    }
}
