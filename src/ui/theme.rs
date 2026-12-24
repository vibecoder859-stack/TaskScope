use super::*;

pub(super) const BG: Color32 = Color32::from_rgb(18, 22, 29);
pub(super) const NAV: Color32 = Color32::from_rgb(13, 17, 23);
pub(super) const PANEL: Color32 = Color32::from_rgb(30, 37, 48);
pub(super) const LINE: Color32 = Color32::from_rgb(47, 57, 71);
pub(super) const INK: Color32 = Color32::from_rgb(230, 237, 246);
pub(super) const MUTED: Color32 = Color32::from_rgb(157, 173, 194);
pub(super) const ACCENT: Color32 = Color32::from_rgb(91, 220, 198);
pub(super) const TINT: Color32 = Color32::from_rgb(24, 58, 60);
pub(super) const LILAC: Color32 = Color32::from_rgb(179, 154, 255);
pub(super) const RED: Color32 = Color32::from_rgb(255, 136, 147);

pub(super) fn apply(ctx: &Context) {
    ctx.set_theme(Theme::Dark);
    ctx.set_visuals(Visuals::dark());
    ctx.global_style_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.extreme_bg_color = NAV;
        v.override_text_color = Some(INK);
        v.faint_bg_color = Color32::from_rgb(23, 28, 37);
        v.selection.bg_fill = TINT;
        v.selection.stroke = Stroke::new(1., ACCENT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1., LINE);
        v.widgets.noninteractive.fg_stroke.color = MUTED;
        v.widgets.inactive.weak_bg_fill = PANEL;
        v.widgets.inactive.bg_fill = PANEL;
        v.widgets.inactive.bg_stroke = Stroke::new(1., LINE);
        v.widgets.hovered.weak_bg_fill = LINE;
        v.widgets.hovered.bg_stroke = Stroke::new(1., MUTED);
        v.widgets.active.bg_stroke = Stroke::new(1., ACCENT);
        v.widgets.active.weak_bg_fill = TINT;
        s.spacing.item_spacing = vec2(10., 6.);
        s.spacing.button_padding = vec2(11., 7.);
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(14.));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
    });
}

fn icon(ui: &Ui, tab: Tab, o: Pos2, color: Color32) {
    let p = ui.painter();
    let stroke = Stroke::new(1.6, color);
    let a = |x: f32, y: f32| o + vec2(x, y);
    let line = |v: &[(f32, f32)]| {
        p.add(Shape::line(
            v.iter().map(|&(x, y)| a(x, y)).collect(),
            stroke,
        ));
    };
    let ring = |x, y, r| {
        p.circle_stroke(a(x, y), r, stroke);
    };
    let rect = |x, y, w, h| {
        p.rect_stroke(
            Rect::from_min_size(a(x, y), vec2(w, h)),
            2,
            stroke,
            StrokeKind::Inside,
        );
    };
    match tab {
        Tab::Processes => {
            rect(1., 2., 17., 15.);
            line(&[(2., 7.), (17., 7.)]);
            line(&[(7., 7.), (7., 16.)]);
        }
        Tab::Performance => line(&[
            (0., 10.),
            (4., 10.),
            (7., 2.),
            (11., 17.),
            (14., 8.),
            (16., 10.),
            (19., 10.),
        ]),
        Tab::Details => {
            for y in [4., 10., 16.] {
                line(&[(1., y), (3., y)]);
                line(&[(6., y), (18., y)]);
            }
        }
        Tab::Startup => {
            line(&[(9., 0.), (9., 9.)]);
            line(&[
                (5., 3.),
                (2., 6.),
                (1., 11.),
                (3., 15.),
                (6., 17.),
                (12., 17.),
                (15., 15.),
                (17., 11.),
                (16., 6.),
                (13., 3.),
            ]);
        }
        Tab::Services => {
            for (x, y) in [(2., 5.), (11., 13.)] {
                line(&[(0., y), (x, y)]);
                rect(x, y - 2.5, 6., 5.);
                line(&[(x + 6., y), (19., y)]);
            }
        }
        Tab::Users => {
            ring(7., 5., 3.4);
            line(&[
                (1., 17.),
                (1., 15.),
                (3., 12.),
                (11., 12.),
                (13., 15.),
                (13., 17.),
            ]);
            line(&[(13., 2.), (15., 4.), (15., 7.), (13., 9.)]);
            line(&[(15., 12.), (18., 14.), (18., 17.)]);
        }
        Tab::History => {
            ring(9., 9., 8.);
            line(&[(9., 4.), (9., 10.), (13., 12.)]);
        }
    }
}

fn meter(ui: &mut Ui, label: &str, value: Option<f32>, color: Color32) {
    ui.horizontal(|ui| {
        ui.colored_label(MUTED, label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.colored_label(color, value.map_or("—".into(), |v| format!("{v:.0}%")));
        });
    });
    let (mut r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.), Sense::hover());
    ui.painter().rect_filled(r, 2, LINE);
    r.set_width(r.width() * value.unwrap_or_default().clamp(0., 100.) / 100.);
    ui.painter().rect_filled(r, 2, color);
}

impl Manager {
    pub(super) fn sidebar(&mut self, ui: &mut Ui) {
        Panel::left("nav")
            .resizable(false)
            .exact_size(190.)
            .frame(Frame::NONE.fill(NAV).inner_margin(14))
            .show(ui, |ui| {
                ui.add_space(7.);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(30., 30.), Sense::hover());
                    ui.painter().rect_filled(r, 8, ACCENT);
                    icon(ui, Tab::Performance, r.min + vec2(5., 6.), NAV);
                    ui.label(RichText::new("TaskScope").size(19.).strong());
                });
                ui.add_space(23.);
                for &(tab, label) in TABS {
                    let active = tab == self.tab;
                    let (r, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::click());
                    response
                        .widget_info(|| WidgetInfo::selected(Role::Button, true, active, label));
                    let color = if active {
                        ACCENT
                    } else if response.hovered() {
                        INK
                    } else {
                        MUTED
                    };
                    if active || response.hovered() || response.has_focus() {
                        ui.painter()
                            .rect_filled(r, 7, if active { TINT } else { PANEL });
                    }
                    icon(ui, tab, r.left_center() + vec2(11., -9.), color);
                    ui.painter().text(
                        r.left_center() + vec2(42., 0.),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(14.),
                        color,
                    );
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() && !active {
                        self.tab = tab;
                        self.selection = Default::default();
                        self.filter.clear();
                        self.selected = None;
                    }
                }
                ui.add_space((ui.available_height() - 121.).max(0.));
                ui.separator();
                ui.add_space(5.);
                let s = &self.snapshot;
                meter(ui, "CPU", s.charts.points.back().and_then(|p| p[0]), ACCENT);
                ui.add_space(6.);
                meter(
                    ui,
                    "Memory",
                    s.charts.points.back().and_then(|p| p[1]),
                    LILAC,
                );
            });
    }

    pub(super) fn header(&mut self, ui: &mut Ui) {
        use std::sync::atomic::Ordering::Relaxed;
        let title = TABS.iter().find(|(tab, _)| *tab == self.tab).unwrap().1;
        let count = match self.tab {
            Tab::Details | Tab::Processes => self.snapshot.processes.len(),
            Tab::Services => self.inventory.services.len(),
            Tab::Startup => self.inventory.startup.len(),
            Tab::Users => self.inventory.sessions.len(),
            Tab::History => self.snapshot.history.len(),
            Tab::Performance => 0,
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(25.).strong());
            if count > 0 {
                Frame::NONE
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(8, 3))
                    .corner_radius(6)
                    .show(ui, |ui| {
                        ui.label(RichText::new(count.to_string()).size(13.).color(MUTED));
                    });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if matches!(self.tab, Tab::Services | Tab::Startup | Tab::Users) {
                    if ui.button("Refresh").clicked() {
                        let _ = self.refresh.send(());
                    }
                } else {
                    let seconds = self.interval.load(Relaxed);
                    ui.menu_button(format!("Update every {seconds} s"), |ui| {
                        for n in [1, 2, 5] {
                            if ui
                                .selectable_label(n == seconds, format!("{n} s"))
                                .clicked()
                            {
                                self.interval.store(n, Relaxed);
                                ui.close();
                            }
                        }
                    });
                    if self.snapshot.total != 0 {
                        ui.colored_label(ACCENT, "Live");
                        let (r, _) = ui.allocate_exact_size(vec2(6., 6.), Sense::hover());
                        ui.painter().circle_filled(r.center(), 3., ACCENT);
                    }
                }
            });
        });
        ui.add_space(10.);
    }
}
