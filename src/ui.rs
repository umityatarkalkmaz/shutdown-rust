//! The egui window. Deliberately thin: every decision -- what is armed, what
//! the countdown reads, what closing the window should do -- belongs to
//! [`Timer`], which is tested. This layer does nothing but read `Timer`'s
//! state and forward events into it, so the UI round that follows this one
//! (driving it with `egui_kittest`) has as little to wire up as possible.

use chrono::{DateTime, Local, NaiveTime, Timelike};
use eframe::egui;
use egui::{FontData, FontDefinitions, FontFamily, RichText, Visuals};

use crate::app::{CloseAction, Mode, Pending, Timer};
use crate::backend::{ShutdownBackend, SystemBackend};
use crate::theme;

/// Where the window reads the current time. Injected rather than called
/// directly so a test can hold the clock still: every assertion about the
/// countdown is an assertion about a specific instant, and a test that reads
/// the real clock would be asserting whatever second it happened to run in.
pub type Clock = Box<dyn Fn() -> DateTime<Local>>;

/// Shown in the confirmation dialog on every platform: Windows forces programs
/// closed, and `shutdown` on Linux and macOS ends them without asking.
const UNSAVED_WORK_WARNING: &str =
    "Open programs will be closed by force. Unsaved work will be lost.";

/// Window title, fixed size and startup, all pinned per docs/SPEC.md section
/// 12's "Theme and layout".
///
/// # Errors
///
/// Returns an error when `eframe` cannot create the native window or run its
/// event loop (for example, no display is available).
pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Shutdown Timer")
            .with_inner_size([400.0, 400.0])
            .with_resizable(false),
        ..Default::default()
    };

    eframe::run_native(
        "Shutdown Timer",
        options,
        Box::new(|cc| {
            install_theme(&cc.egui_ctx);
            Ok(Box::new(GuiApp::new(SystemBackend)))
        }),
    )
}

/// Applies the font and the palette. Public because the UI tests build the
/// window without going through [`run`], and a test that skipped this would be
/// driving a differently-configured application than the one that ships.
pub fn install_theme(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_visuals(visuals());
}

/// Loads only the one proportional face the interface ever draws, rather than
/// egui's four embedded fonts -- see the `epaint_default_fonts` note in
/// `Cargo.toml`.
fn fonts() -> FontDefinitions {
    const FACE: &str = "Ubuntu-Light";

    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        FACE.to_owned(),
        std::sync::Arc::new(FontData::from_static(epaint_default_fonts::UBUNTU_LIGHT)),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push(FACE.to_owned());
    }
    fonts
}

/// Catppuccin Mocha, fixed throughout -- SPEC.md section 12.
fn visuals() -> Visuals {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = theme::BASE;
    visuals.window_fill = theme::BASE;
    visuals.extreme_bg_color = theme::SURFACE;
    visuals.faint_bg_color = theme::SURFACE;
    visuals.override_text_color = Some(theme::TEXT);

    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.bg_fill = theme::SURFACE;
        widget.weak_bg_fill = theme::SURFACE;
    }
    visuals.widgets.noninteractive.bg_fill = theme::BASE;
    visuals.widgets.noninteractive.weak_bg_fill = theme::BASE;
    visuals.selection.bg_fill = theme::IDLE;
    visuals
}

/// Bridges `Timer`'s state to egui. Holds nothing `Timer` itself does not
/// already track except what is purely presentational: a pending
/// confirmation waiting on the user's Yes/No, a close warning waiting on the
/// same, and the one error `Timer` has no slot for -- a request rejected by
/// `prepare` before anything was ever armed.
pub struct GuiApp<B: ShutdownBackend> {
    timer: Timer<B>,
    clock: Clock,
    pending_confirmation: Option<Pending>,
    validation_error: Option<String>,
    close_confirmation: Option<String>,
    close_confirmed: bool,
}

impl<B: ShutdownBackend> GuiApp<B> {
    /// The window as it runs for real: whatever backend the platform gives it,
    /// reading the system clock.
    pub fn new(backend: B) -> Self {
        Self::with_clock(backend, Box::new(Local::now))
    }

    /// The same window with its clock supplied from outside. This is what the
    /// UI tests build; nothing else should need it.
    pub fn with_clock(backend: B, clock: Clock) -> Self {
        let mut timer = Timer::new(backend);
        // Matches the Python original's `QTimeEdit` starting on the current
        // time, rather than midnight.
        let now = clock();
        timer.set_target(NaiveTime::from_hms_opt(now.hour(), now.minute(), 0).unwrap_or_default());

        GuiApp {
            timer,
            clock,
            pending_confirmation: None,
            validation_error: None,
            close_confirmation: None,
            close_confirmed: false,
        }
    }

    fn draw_duration_tab(&mut self, ui: &mut egui::Ui) {
        let (mut hours, mut minutes, mut seconds) = self.timer.duration();

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label("Hours");
                // Capped at 23, not 24: 23h59m59s is 86399s, always inside
                // MAX_DELAY_SECONDS, so no combination of these three fields
                // can ever express a request the core would refuse -- the gap
                // SPEC.md section 3 calls out in the Python original.
                ui.add(egui::DragValue::new(&mut hours).range(0..=23));
            });
            ui.vertical(|ui| {
                ui.label("Minutes");
                ui.add(egui::DragValue::new(&mut minutes).range(0..=59));
            });
            ui.vertical(|ui| {
                ui.label("Seconds");
                ui.add(egui::DragValue::new(&mut seconds).range(0..=59));
            });
        });
        self.timer.set_duration(hours, minutes, seconds);

        ui.horizontal(|ui| {
            if ui.button("15m").clicked() {
                self.timer.apply_preset(15);
            }
            if ui.button("30m").clicked() {
                self.timer.apply_preset(30);
            }
            if ui.button("1h").clicked() {
                self.timer.apply_preset(60);
            }
        });
    }

    fn draw_specific_time_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("Select Shutdown Time:");
        let target = self.timer.target();
        let mut hour = target.hour();
        let mut minute = target.minute();

        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut hour).range(0..=23));
            ui.label(":");
            ui.add(egui::DragValue::new(&mut minute).range(0..=59));
        });

        if let Some(new_target) = NaiveTime::from_hms_opt(hour, minute, 0) {
            self.timer.set_target(new_target);
        }
    }

    /// The confirmation dialog every idle -> armed transition passes through
    /// -- SPEC.md section 12, "Confirmation dialog".
    fn draw_confirmation_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_confirmation.clone() else {
            return;
        };

        egui::Modal::new(egui::Id::new("confirm_shutdown")).show(ctx, |ui| {
            ui.heading("Confirm Shutdown");
            ui.label(format!(
                "Requested: {}",
                pending
                    .plan
                    .requested_at
                    .with_timezone(&Local)
                    .format("%H:%M:%S")
            ));
            if pending.is_rounded() {
                ui.label(format!(
                    "Effective: {}",
                    pending
                        .plan
                        .effective_at
                        .with_timezone(&Local)
                        .format("%H:%M:%S")
                ));
            }
            ui.label(UNSAVED_WORK_WARNING);
            ui.horizontal(|ui| {
                // "No" is the default per SPEC.md; drawn first so it is the
                // one a keyboard user reaches first, and it is what a click
                // outside the dialog area falls through to below.
                let no = ui.button("No");
                let yes = ui.button("Yes");
                if yes.clicked() {
                    let now = (self.clock)();
                    match self.timer.refresh(&pending, now) {
                        Ok(pending) => self.timer.confirm(&pending, now),
                        Err(err) => self.validation_error = Some(err.to_string()),
                    }
                    self.pending_confirmation = None;
                } else if no.clicked() {
                    self.pending_confirmation = None;
                }
            });
        });
    }

    /// SPEC.md section 12, "Window close while armed".
    fn draw_close_confirmation(&mut self, ctx: &egui::Context) {
        let Some(message) = self.close_confirmation.clone() else {
            return;
        };

        egui::Modal::new(egui::Id::new("confirm_close")).show(ctx, |ui| {
            ui.label(message);
            ui.horizontal(|ui| {
                if ui.button("Close anyway").clicked() {
                    self.close_confirmation = None;
                    self.close_confirmed = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button("Keep window open").clicked() {
                    self.close_confirmation = None;
                }
            });
        });
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if !close_requested || self.close_confirmed {
            return;
        }

        match self.timer.close_action() {
            CloseAction::Close => {}
            CloseAction::Confirm { message } => {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_confirmation = Some(message);
            }
        }
    }
}

impl<B: ShutdownBackend + 'static> eframe::App for GuiApp<B> {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = (self.clock)();
        self.timer.tick(now);
        self.handle_close_request(&ctx);

        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_enabled_ui(!self.timer.is_locked(), |ui| {
                let mut mode = self.timer.mode();
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut mode, Mode::Duration, "Timer Duration");
                    ui.selectable_value(&mut mode, Mode::SpecificTime, "Specific Time");
                });
                self.timer.set_mode(mode);

                match mode {
                    Mode::Duration => self.draw_duration_tab(ui),
                    Mode::SpecificTime => self.draw_specific_time_tab(ui),
                }
            });

            ui.add_space(15.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(self.timer.status_line()).size(12.0));
                if let Some(error) = self.timer.error_line() {
                    ui.colored_label(theme::FALLBACK, error);
                }
                if let Some(error) = &self.validation_error {
                    ui.colored_label(theme::FALLBACK, error);
                }

                ui.add_space(10.0);
                let countdown = self.timer.countdown_text(now);
                ui.label(
                    RichText::new(countdown)
                        .size(36.0)
                        .strong()
                        .color(self.timer.countdown_color()),
                );
            });

            ui.add_space(15.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.timer.is_locked(),
                        egui::Button::new("Schedule Shutdown"),
                    )
                    .clicked()
                {
                    match self.timer.prepare(now) {
                        Ok(pending) => {
                            self.validation_error = None;
                            self.pending_confirmation = Some(pending);
                        }
                        Err(err) => self.validation_error = Some(err.to_string()),
                    }
                }
                if ui
                    .add_enabled(
                        self.timer.can_cancel(),
                        egui::Button::new("Cancel Shutdown"),
                    )
                    .clicked()
                {
                    let _ = self.timer.cancel(now);
                }
            });
        });

        self.draw_confirmation_dialog(&ctx);
        self.draw_close_confirmation(&ctx);

        // Keeps the countdown live only while it is actually counting down;
        // SPEC.md section 11 requires accuracy while armed, not a ticking clock
        // while idle. Input events (button clicks, DragValue drags, modal
        // interaction) already trigger their own repaint in Idle.
        if !matches!(self.timer.status(), crate::app::Status::Idle) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}
