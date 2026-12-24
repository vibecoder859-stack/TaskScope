use super::*;
use crate::data::performance::SAMPLES;

pub(super) fn show(ui: &mut Ui, s: &Snapshot) {
    let charts = &s.charts;
    ui.horizontal(|ui| {
        ui.colored_label(MUTED, "Last 60 samples   ·   Newest on the right");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(Label::new(&charts.cpu).truncate());
        });
    });
    ui.separator();
    let height = ((ui.available_height() - 32.) / 5.).clamp(88., 175.);
    ScrollArea::vertical().show(ui, |ui| {
        for (i, (name, note, color)) in [
            ("CPU", "All logical processors".to_owned(), ACCENT),
            (
                "Memory",
                format!("{} of {}", bytes(s.memory), bytes(s.total)),
                Color32::from_rgb(179, 154, 255),
            ),
            (
                "Disk",
                "Physical read + write".into(),
                Color32::from_rgb(105, 171, 255),
            ),
            (
                "Network",
                "Receive + send".into(),
                Color32::from_rgb(248, 177, 95),
            ),
            ("GPU", charts.gpu.clone(), Color32::from_rgb(239, 125, 183)),
        ]
        .into_iter()
        .enumerate()
        {
            let rate = i == 2 || i == 3;
            let fmt = |n: f32| {
                if rate {
                    format!("{}/s", bytes(n as u64))
                } else {
                    format!("{n:.1}%")
                }
            };
            let value = charts.points.back().and_then(|p| p[i]);
            let max = if rate {
                charts
                    .points
                    .iter()
                    .filter_map(|p| p[i])
                    .fold(1024., f32::max)
                    * 1.1
            } else {
                100.
            };
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    vec2(202., height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(188.);
                        ui.add_space(7.);
                        ui.label(RichText::new(name).strong().size(16.));
                        ui.label(
                            RichText::new(value.map(fmt).unwrap_or_else(|| {
                                if charts.points.len() < 2 {
                                    "Sampling…".into()
                                } else {
                                    "Unavailable".into()
                                }
                            }))
                            .size(20.)
                            .color(color),
                        );
                        ui.add(Label::new(RichText::new(&note).size(12.).color(MUTED)).truncate())
                            .on_hover_text(note);
                    },
                );
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height - 4.), Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 4, color.gamma_multiply(0.035));
                let grid = Stroke::new(1., color.gamma_multiply(0.16));
                for k in 0..=12 {
                    let x = rect.left() + rect.width() * k as f32 / 12.;
                    painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], grid);
                }
                for k in 0..=4 {
                    let y = rect.top() + rect.height() * k as f32 / 4.;
                    painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], grid);
                }
                let dx = rect.width() / (SAMPLES - 1) as f32;
                let mut prev: Option<Pos2> = None;
                for (j, point) in charts.points.iter().rev().enumerate() {
                    let Some(v) = point[i] else {
                        prev = None;
                        continue;
                    };
                    let a = pos2(
                        rect.right() - dx * j as f32,
                        rect.bottom() - rect.height() * (v / max).clamp(0., 1.),
                    );
                    if let Some(b) = prev {
                        painter.add(Shape::convex_polygon(
                            vec![a, b, pos2(b.x, rect.bottom()), pos2(a.x, rect.bottom())],
                            color.gamma_multiply(0.13),
                            Stroke::NONE,
                        ));
                        painter.line_segment([a, b], Stroke::new(2., color));
                    } else {
                        painter.circle_filled(a, 3., color);
                    }
                    prev = Some(a);
                }
                painter.text(
                    rect.left_top() + vec2(6., 4.),
                    Align2::LEFT_TOP,
                    fmt(max),
                    FontId::proportional(11.),
                    MUTED,
                );
                if let Some(mouse) = response.hover_pos() {
                    let j = ((rect.right() - mouse.x) / dx).round() as usize;
                    if let Some(point) = charts.points.iter().rev().nth(j) {
                        painter.vline(
                            rect.right() - j as f32 * dx,
                            rect.y_range(),
                            Stroke::new(1., color),
                        );
                        response.on_hover_text(format!(
                            "{} samples ago   ·   {}",
                            j,
                            point[i].map(fmt).unwrap_or_else(|| "Unavailable".into())
                        ));
                    }
                }
            });
        }
    });
}
