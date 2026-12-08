//! Dark control window for battery, Sound Master EQ, and game mode.

use crate::discover::{connect, ConnectOptions, TransportChoice};
use crate::protocol::{BatteryLevel, BatteryStatus, EqPreset};
use crate::session::{Session, SessionError};
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, Context, CornerRadius, FontId, Layout,
    Margin, Rect, RichText, Sense, Stroke, TextStyle, Vec2,
};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::mpsc;

const BG: Color32 = Color32::from_rgb(17, 17, 19);
const CARD: Color32 = Color32::from_rgb(28, 28, 31);
const HOVER: Color32 = Color32::from_rgb(38, 38, 42);
const TEXT: Color32 = Color32::from_rgb(244, 244, 245);
const MUTED: Color32 = Color32::from_rgb(138, 138, 147);
const WARN: Color32 = Color32::from_rgb(224, 140, 140);

const PRESETS: [EqPreset; 3] = [EqPreset::Balanced, EqPreset::Serenade, EqPreset::Bass];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Connecting,
    Ready,
    Failed,
}

#[derive(Clone)]
struct Model {
    phase: Phase,
    name: String,
    battery: Option<BatteryStatus>,
    eq: Option<EqPreset>,
    game: Option<bool>,
    busy: bool,
    message: Option<String>,
}

impl Model {
    fn connecting() -> Self {
        Self {
            phase: Phase::Connecting,
            name: "Nord Buds".to_owned(),
            battery: None,
            eq: None,
            game: None,
            busy: true,
            message: None,
        }
    }
}

enum Cmd {
    Connect,
    Refresh,
    SetEq(EqPreset),
    SetGame(bool),
}

pub fn run() -> anyhow::Result<()> {
    let state = std::sync::Arc::new(Mutex::new(Model::connecting()));
    let (tx, rx) = mpsc::unbounded_channel();
    let worker_state = std::sync::Arc::clone(&state);
    let worker = std::thread::Builder::new()
        .name("nord-buds".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            runtime.block_on(worker_loop(rx, worker_state));
        })
        .expect("worker thread");
    let _ = tx.send(Cmd::Connect);

    let result = eframe::run_native(
        "Nord Buds",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Nord Buds")
                .with_inner_size([400.0, 440.0])
                .with_min_inner_size([360.0, 400.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            apply_theme(&cc.egui_ctx);
            Ok(Box::new(NordApp {
                cmd_tx: Some(tx),
                worker: Some(worker),
                state,
            }))
        }),
    );
    result.map_err(|err| anyhow::anyhow!("{err}"))
}

struct NordApp {
    cmd_tx: Option<mpsc::UnboundedSender<Cmd>>,
    worker: Option<JoinHandle<()>>,
    state: std::sync::Arc<Mutex<Model>>,
}

impl Drop for NordApp {
    fn drop(&mut self) {
        drop(self.cmd_tx.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl eframe::App for NordApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint_after(Duration::from_millis(200));
        let model = snapshot(&self.state);
        CentralPanel::default().show(ui, |ui| self.show(ui, &model));
    }
}

impl NordApp {
    fn show(&mut self, ui: &mut egui::Ui, model: &Model) {
        self.header(ui, model);
        ui.add_space(36.0);
        section_title(ui, "Battery");
        ui.add_space(12.0);
        battery_row(ui, model.battery);
        ui.add_space(36.0);
        section_title(ui, "Sound");
        ui.add_space(12.0);
        self.eq_row(ui, model);
        ui.add_space(28.0);
        self.game_row(ui, model);
        if let Some(message) = &model.message {
            ui.add_space(28.0);
            ui.label(
                RichText::new(message)
                    .color(if model.phase == Phase::Failed {
                        WARN
                    } else {
                        MUTED
                    })
                    .size(13.0),
            );
        }
        if model.phase == Phase::Failed {
            ui.add_space(12.0);
            if self.text_button(ui, "Try again").clicked() {
                self.request(Cmd::Connect);
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, model: &Model) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(title_text(&model.name)).size(18.0));
                ui.add_space(6.0);
                status_line_ui(ui, model);
            });
            if model.phase == Phase::Ready {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.text_button(ui, "Refresh").clicked() && !model.busy {
                        self.request(Cmd::Refresh);
                    }
                });
            }
        });
    }

    fn eq_row(&mut self, ui: &mut egui::Ui, model: &Model) {
        let enabled = model.phase == Phase::Ready && !model.busy;
        if let Some(preset) = segmented(ui, model.eq, enabled) {
            self.request(Cmd::SetEq(preset));
        }
    }

    fn game_row(&mut self, ui: &mut egui::Ui, model: &Model) {
        let enabled = model.phase == Phase::Ready && !model.busy && model.game.is_some();
        let on = model.game.unwrap_or(false);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 36.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(RichText::new("Game mode").size(15.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if toggle(ui, on, enabled).clicked() {
                        self.request(Cmd::SetGame(!on));
                    }
                });
            },
        );
    }

    fn request(&mut self, cmd: Cmd) {
        let mut accepted = false;
        with_model(&self.state, |model| {
            if model.busy {
                return;
            }
            model.busy = true;
            model.message = None;
            if matches!(cmd, Cmd::Connect) {
                model.phase = Phase::Connecting;
            }
            accepted = true;
        });
        if !accepted {
            return;
        }
        if let Some(tx) = &self.cmd_tx {
            if tx.send(cmd).is_err() {
                with_model(&self.state, |model| {
                    model.busy = false;
                    model.phase = Phase::Failed;
                    model.message = Some("The connection closed.".to_owned());
                });
            }
        }
    }

    fn text_button(&mut self, ui: &mut egui::Ui, label: &str) -> egui::Response {
        let button = Button::new(RichText::new(label).size(13.0).color(MUTED)).frame(false);
        ui.add(button)
    }
}

fn segmented(ui: &mut egui::Ui, selected: Option<EqPreset>, enabled: bool) -> Option<EqPreset> {
    let height = 40.0;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(12), CARD);

    let segment_width = rect.width() / PRESETS.len() as f32;
    let pointer = response.interact_pointer_pos();
    let mut chosen = None;
    for (index, preset) in PRESETS.into_iter().enumerate() {
        let segment = Rect::from_min_size(
            egui::pos2(rect.left() + index as f32 * segment_width, rect.top()),
            Vec2::new(segment_width, rect.height()),
        );
        let is_selected = selected == Some(preset);
        if is_selected {
            painter.rect_filled(segment.shrink(4.0), CornerRadius::same(9), TEXT);
        }
        let color = if is_selected { BG } else { TEXT };
        painter.text(
            segment.center(),
            Align2::CENTER_CENTER,
            preset_label(preset),
            FontId::proportional(14.0),
            if enabled || is_selected { color } else { MUTED },
        );
        if enabled && response.clicked() && !is_selected {
            if let Some(pos) = pointer {
                if segment.contains(pos) {
                    chosen = Some(preset);
                }
            }
        }
    }
    chosen
}

fn toggle(ui: &mut egui::Ui, on: bool, enabled: bool) -> egui::Response {
    let width = 46.0;
    let height = 28.0;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), sense);
    let track = if on { TEXT } else { HOVER };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(14), track);
    let knob_x = if on {
        rect.right() - 14.0
    } else {
        rect.left() + 14.0
    };
    let knob = if on { BG } else { TEXT };
    ui.painter()
        .circle_filled(egui::pos2(knob_x, rect.center().y), 10.0, knob);
    response
}

fn battery_row(ui: &mut egui::Ui, battery: Option<BatteryStatus>) {
    ui.columns(3, |cols| {
        level_column(&mut cols[0], "Left", battery.and_then(|item| item.left));
        level_column(&mut cols[1], "Right", battery.and_then(|item| item.right));
        level_column(&mut cols[2], "Case", battery.and_then(|item| item.case));
    });
}

fn level_column(ui: &mut egui::Ui, label: &str, level: Option<BatteryLevel>) {
    ui.vertical_centered(|ui| {
        let percent = match level {
            Some(level) => format!("{}%", level.percent),
            None => "–".to_owned(),
        };
        ui.label(RichText::new(percent).size(32.0));
        let caption = if level.is_some_and(|level| level.charging) {
            format!("{label} · charging")
        } else {
            label.to_owned()
        };
        ui.label(RichText::new(caption).color(MUTED).size(12.0));
    });
}

fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).color(MUTED).size(12.0));
}

fn status_line_ui(ui: &mut egui::Ui, model: &Model) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 14.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 3.0, status_color(model));
        ui.label(RichText::new(status_line(model)).color(MUTED).size(13.0));
    });
}

fn status_color(model: &Model) -> Color32 {
    match model.phase {
        Phase::Ready if !model.busy => TEXT,
        Phase::Failed => WARN,
        Phase::Connecting | Phase::Ready => MUTED,
    }
}

fn title_text(name: &str) -> &str {
    if name.to_ascii_lowercase().contains("nord buds") || name.is_empty() {
        "Nord Buds"
    } else {
        name
    }
}

fn status_line(model: &Model) -> &'static str {
    match model.phase {
        Phase::Connecting => "Looking for your buds",
        Phase::Ready if model.busy => "Working",
        Phase::Ready => "Connected",
        Phase::Failed => "Not connected",
    }
}

fn preset_label(preset: EqPreset) -> &'static str {
    match preset {
        EqPreset::Balanced => "Balanced",
        EqPreset::Serenade => "Serenade",
        EqPreset::Bass => "Bass",
    }
}

fn apply_theme(ctx: &Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.visuals.window_fill = BG;
        style.visuals.panel_fill = BG;
        style.visuals.extreme_bg_color = BG;
        style.visuals.faint_bg_color = CARD;
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.widgets.noninteractive.bg_fill = BG;
        style.visuals.widgets.noninteractive.weak_bg_fill = BG;
        style.visuals.widgets.noninteractive.fg_stroke.color = TEXT;
        style.visuals.widgets.inactive.bg_fill = CARD;
        style.visuals.widgets.inactive.weak_bg_fill = CARD;
        style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        style.visuals.widgets.hovered.bg_fill = HOVER;
        style.visuals.widgets.hovered.weak_bg_fill = HOVER;
        style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        style.visuals.widgets.active.bg_fill = TEXT;
        style.visuals.widgets.active.weak_bg_fill = TEXT;
        style.visuals.widgets.active.fg_stroke.color = BG;
        style.visuals.selection.bg_fill = HOVER;
        style.visuals.selection.stroke = Stroke::NONE;
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(8.0, 4.0);
        style.spacing.window_margin = Margin::symmetric(28, 32);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(15.0));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.0));
    });
}

fn snapshot(state: &Mutex<Model>) -> Model {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn with_model(state: &Mutex<Model>, update: impl FnOnce(&mut Model)) {
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    update(&mut guard);
}

async fn worker_loop(mut rx: mpsc::UnboundedReceiver<Cmd>, state: std::sync::Arc<Mutex<Model>>) {
    let mut session: Option<Session> = None;
    loop {
        let cmd = next_command(&mut rx, session.is_some()).await;
        match cmd {
            CommandWait::Stop => break,
            CommandWait::Refresh => {
                session = refresh_battery(session, &state).await;
            }
            CommandWait::Cmd(Cmd::Connect) => {
                if let Some(open) = session.take() {
                    let _ = open.close().await;
                }
                session = open_session(&state).await;
            }
            CommandWait::Cmd(Cmd::Refresh) => {
                if let Some(open) = &session {
                    read_state(open, &state, true).await;
                    if phase_of(&state) == Phase::Failed {
                        session = None;
                    }
                } else {
                    with_model(&state, |model| model.busy = false);
                }
            }
            CommandWait::Cmd(Cmd::SetEq(preset)) => {
                session = set_eq(session, &state, preset).await;
            }
            CommandWait::Cmd(Cmd::SetGame(on)) => {
                session = set_game(session, &state, on).await;
            }
        }
    }
    if let Some(open) = session {
        let _ = open.close().await;
    }
}

enum CommandWait {
    Cmd(Cmd),
    Refresh,
    Stop,
}

async fn next_command(rx: &mut mpsc::UnboundedReceiver<Cmd>, refresh: bool) -> CommandWait {
    if refresh {
        match tokio::time::timeout(Duration::from_secs(20), rx.recv()).await {
            Ok(Some(cmd)) => CommandWait::Cmd(cmd),
            Ok(None) => CommandWait::Stop,
            Err(_) => CommandWait::Refresh,
        }
    } else {
        match rx.recv().await {
            Some(cmd) => CommandWait::Cmd(cmd),
            None => CommandWait::Stop,
        }
    }
}

async fn refresh_battery(session: Option<Session>, state: &Mutex<Model>) -> Option<Session> {
    let open = session?;
    match open.battery().await {
        Ok(battery) => {
            with_model(state, |model| model.battery = Some(battery));
            Some(open)
        }
        Err(err) if link_dead(&err) => {
            fail_link(
                state,
                "The buds disconnected. Close HeyMelody if it is open.",
            );
            None
        }
        Err(_) => Some(open),
    }
}

async fn set_eq(
    session: Option<Session>,
    state: &Mutex<Model>,
    preset: EqPreset,
) -> Option<Session> {
    let Some(open) = session else {
        with_model(state, |model| model.busy = false);
        return None;
    };
    match open.eq_set(preset).await {
        Ok(status) => {
            with_model(state, |model| {
                model.busy = false;
                model.eq = status.preset.or(Some(preset));
                model.message = (status.preset_id != preset.id())
                    .then(|| format!("The buds report EQ id {}.", status.preset_id));
            });
            Some(open)
        }
        Err(err) => note_command_error(state, Some(open), err),
    }
}

async fn set_game(session: Option<Session>, state: &Mutex<Model>, on: bool) -> Option<Session> {
    let Some(open) = session else {
        with_model(state, |model| model.busy = false);
        return None;
    };
    match open.game_set(on).await {
        Ok(actual) => {
            with_model(state, |model| {
                model.busy = false;
                model.game = Some(actual);
                model.message =
                    (actual != on).then(|| "The buds kept the previous game mode.".to_owned());
            });
            Some(open)
        }
        Err(err) => note_command_error(state, Some(open), err),
    }
}

async fn open_session(state: &Mutex<Model>) -> Option<Session> {
    with_model(state, |model| {
        model.phase = Phase::Connecting;
        model.busy = true;
        model.message = None;
    });
    match connect(ConnectOptions {
        address: None,
        transport: TransportChoice::Auto,
    })
    .await
    {
        Ok(connected) => {
            let name = if connected.name.is_empty() {
                "Nord Buds 3R".to_owned()
            } else {
                connected.name
            };
            with_model(state, |model| model.name = name);
            read_state(&connected.session, state, true).await;
            if phase_of(state) == Phase::Failed {
                let _ = connected.session.close().await;
                None
            } else {
                with_model(state, |model| {
                    model.phase = Phase::Ready;
                    model.busy = false;
                });
                Some(connected.session)
            }
        }
        Err(err) => {
            with_model(state, |model| {
                model.phase = Phase::Failed;
                model.busy = false;
                model.message = Some(format!(
                    "{err}. Close HeyMelody if it is open, then try again."
                ));
            });
            None
        }
    }
}

async fn read_state(session: &Session, state: &Mutex<Model>, clear_message: bool) {
    let battery = session.battery().await;
    let eq = session.eq_get().await;
    let game = session.game_get().await;
    if let Err(err) = &battery {
        if link_dead(err) {
            fail_link(
                state,
                "The buds disconnected. Close HeyMelody if it is open.",
            );
            return;
        }
    }
    with_model(state, |model| {
        if let Ok(battery) = battery {
            model.battery = Some(battery);
        }
        if let Ok(eq) = eq {
            model.eq = eq.preset;
        }
        if let Ok(game) = game {
            model.game = Some(game);
        }
        if clear_message {
            model.message = None;
        }
        model.busy = false;
    });
}

fn note_command_error(
    state: &Mutex<Model>,
    session: Option<Session>,
    err: SessionError,
) -> Option<Session> {
    if link_dead(&err) {
        fail_link(
            state,
            "The buds disconnected. Close HeyMelody if it is open.",
        );
        None
    } else {
        with_model(state, |model| {
            model.busy = false;
            model.message = Some(err.to_string());
        });
        session
    }
}

fn fail_link(state: &Mutex<Model>, message: &str) {
    with_model(state, |model| {
        model.phase = Phase::Failed;
        model.busy = false;
        model.message = Some(message.to_owned());
    });
}

fn phase_of(state: &Mutex<Model>) -> Phase {
    snapshot(state).phase
}

fn link_dead(err: &SessionError) -> bool {
    matches!(err, SessionError::Closed | SessionError::Io(_))
}
