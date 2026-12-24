use crate::{
    Wake,
    actions::{self, Action},
    data::{self, Key, Process, Snapshot},
};
use egui::*;
use egui_extras::{Column, TableBuilder};
use std::sync::{Arc, mpsc};

mod theme;
use std::sync::atomic::AtomicU64;
use theme::*;

#[derive(PartialEq, Eq, Clone, Copy, Debug, Hash)]
enum Tab {
    Processes,
    Performance,
    Details,
    Startup,
    Services,
    Users,
    History,
}
mod performance;
mod tabs;
const TABS: &[(Tab, &str)] = &[
    (Tab::Processes, "Processes"),
    (Tab::Performance, "Performance"),
    (Tab::Details, "Details"),
    (Tab::Startup, "Startup apps"),
    (Tab::Services, "Services"),
    (Tab::Users, "Users"),
    (Tab::History, "App history"),
];

struct Confirm {
    title: String,
    message: String,
    action: Option<Action>,
}

impl Confirm {
    fn end(label: &str, targets: Vec<Process>) -> Self {
        let blocked = targets.iter().find(|p| p.critical || p.key.born == 0);
        let message = if let Some(b) = blocked {
            if b.critical {
                format!(
                    "{} is critical or protected. Ending it could destabilize Windows. This action is blocked.",
                    b.name
                )
            } else {
                format!(
                    "Cannot verify {}. It may have exited or require administrator rights. No processes will be ended.",
                    b.name
                )
            }
        } else {
            let lines = targets
                .iter()
                .map(|p| format!("{}  ·  PID {}", p.name, p.key.pid))
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "Unsaved work may be lost. End the following {} process(es)?\n\n{lines}",
                targets.len()
            )
        };
        Self {
            title: label.into(),
            message,
            action: blocked.is_none().then_some(Action::End(targets)),
        }
    }
}

pub struct Manager {
    rx: mpsc::Receiver<Result<Arc<Snapshot>, String>>,
    snapshot: Arc<Snapshot>,
    sender: mpsc::Sender<Action>,
    results: mpsc::Receiver<Result<String, String>>,
    pending: Option<Confirm>,
    busy: bool,
    notice: Option<Result<String, String>>,
    tab: Tab,
    filter: String,
    selected: Option<Key>,
    sort: (usize, bool),
    rows: Option<ProcessRows>,
    refresh: mpsc::Sender<()>,
    lists: mpsc::Receiver<Arc<data::Inventory>>,
    inventory: Arc<data::Inventory>,
    selection: tabs::Selection,
    interval: Arc<AtomicU64>,
}

// Reuse ordering and filtering across input/hover frames. Indices only
// refer to the current snapshot, invalidated in receive().
struct ProcessRows {
    tab: Tab,
    sort: (usize, bool),
    filter: String,
    indices: Arc<[usize]>,
}

fn contains(text: &str, query: &str) -> bool {
    query.is_empty()
        || if text.is_ascii() {
            text.as_bytes()
                .windows(query.len())
                .any(|part| part.eq_ignore_ascii_case(query.as_bytes()))
        } else {
            text.to_lowercase().contains(query)
        }
}

fn bytes(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB"] {
        if v < 1024. || unit == "TiB" {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1024.;
    }
    unreachable!()
}
fn matches(p: &Process, q: &str) -> bool {
    contains(&p.name, q)
        || (q.bytes().all(|b| b.is_ascii_digit()) && p.key.pid.to_string().contains(q))
}
fn compare(a: &Process, b: &Process, index: usize) -> std::cmp::Ordering {
    match index {
        0 if a.name.is_ascii() && b.name.is_ascii() => a
            .name
            .bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.name.bytes().map(|c| c.to_ascii_lowercase())),
        0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        1 => a.key.pid.cmp(&b.key.pid),
        2 => a.cpu.total_cmp(&b.cpu),
        3 => a.memory.cmp(&b.memory),
        _ => a.disk.cmp(&b.disk),
    }
    .then(a.key.pid.cmp(&b.key.pid))
}

fn cell(ui: &mut Ui, value: &str) {
    ui.add(Label::new(value).truncate().selectable(false))
        .on_hover_text(value);
}

fn table<'a>(ui: &'a mut Ui, tab: Tab, widths: &[f32]) -> TableBuilder<'a> {
    let mut t = TableBuilder::new(ui)
        .id_salt(tab)
        .striped(true)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center));
    for &width in widths {
        t = t.column(
            if width == 0. {
                Column::remainder().at_least(60.)
            } else {
                Column::exact(width)
            }
            .clip(true),
        );
    }
    t
}

impl Manager {
    pub fn new(ctx: &Context, wake: impl Fn(Wake) + Clone + Send + 'static) -> Self {
        theme::apply(ctx);
        let interval = Arc::new(AtomicU64::new(2));
        let action = wake.clone();
        let (sender, results) = actions::worker(move || action(Wake::Action));
        let inventory = wake.clone();
        let (refresh, lists) = data::inventory(move || inventory(Wake::Inventory));
        Self {
            rx: data::collect(interval.clone(), move || wake(Wake::Sample)),
            interval,
            snapshot: Default::default(),
            sender,
            results,
            pending: None,
            busy: false,
            notice: None,
            refresh,
            lists,
            inventory: Default::default(),
            selection: Default::default(),
            tab: Tab::Processes,
            filter: String::new(),
            selected: None,
            sort: (3, true),
            rows: None,
        }
    }

    fn search(&mut self, ui: &mut Ui, hint: &str) {
        if ui
            .add_sized(
                [222., 30.],
                TextEdit::singleline(&mut self.filter)
                    .hint_text(hint)
                    .frame(
                        Frame::NONE
                            .fill(NAV)
                            .stroke(Stroke::new(1., LINE))
                            .corner_radius(6)
                            .inner_margin(Margin::symmetric(9, 6)),
                    ),
            )
            .changed()
        {
            self.selected = None;
            self.selection = Default::default();
        }
        if !self.filter.is_empty() && ui.small_button("Clear").clicked() {
            self.filter.clear();
        }
    }

    fn end_buttons(&mut self, ui: &mut Ui, selected: Option<&Process>, s: &Snapshot, menu: bool) {
        for (label, tree) in [("End task", false), ("End process tree", true)] {
            if ui
                .add_enabled(selected.is_some() && !self.busy, Button::new(label))
                .clicked()
                && let Some(p) = selected
            {
                let targets = if tree {
                    actions::tree(p, &s.processes)
                } else {
                    vec![p.clone()]
                };
                self.pending = Some(Confirm::end(label, targets));
                if menu {
                    ui.close();
                }
            }
        }
    }

    fn process_row(&mut self, response: Response, p: &Process, s: &Snapshot) {
        if response.clicked() || response.secondary_clicked() {
            self.selected = Some(p.key);
        }
        if self.selected != Some(p.key) {
            return;
        }
        // A refresh can reorder rows while the menu is open. Follow the process identity.
        Popup::context_menu(&response)
            .id(Id::unique(("task-menu", self.tab, p.key)))
            .show(|ui| {
                ui.set_width(202.);
                ui.add(Label::new(RichText::new(p.name.as_ref()).strong()).truncate());
                ui.colored_label(MUTED, format!("PID {}", p.key.pid));
                if p.critical {
                    ui.colored_label(RED, "Critical or protected process");
                }
                ui.separator();
                self.end_buttons(ui, Some(p), s, true);
            });
    }

    fn process_indices(&mut self, s: &Snapshot) -> Arc<[usize]> {
        if let Some(rows) = &self.rows
            && rows.tab == self.tab
            && rows.sort == self.sort
            && rows.filter == self.filter
        {
            return rows.indices.clone();
        }
        let q = self.filter.trim().to_lowercase();
        let details = self.tab == Tab::Details;
        let mut indices: Vec<_> = s
            .processes
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                (matches(p, &q) || (details && (contains(&p.user, &q) || contains(&p.path, &q))))
                    .then_some(i)
            })
            .collect();
        let sort = if details { 1 } else { self.sort.0 };
        indices.sort_unstable_by(|&a, &b| compare(&s.processes[a], &s.processes[b], sort));
        if !details && self.sort.1 {
            indices.reverse();
        }
        let indices: Arc<[usize]> = indices.into();
        self.rows = Some(ProcessRows {
            tab: self.tab,
            sort: self.sort,
            filter: self.filter.clone(),
            indices: indices.clone(),
        });
        indices
    }

    fn processes(&mut self, ui: &mut Ui, s: &Snapshot) {
        let selected = s.processes.iter().find(|p| Some(p.key) == self.selected);
        ui.horizontal(|ui| {
            self.search(ui, "Search by name or PID");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.end_buttons(ui, selected, s, false);
            });
        });
        if let Some(p) = selected
            && p.critical
        {
            ui.colored_label(
                RED,
                "Critical or protected process. Ending this process is blocked.",
            );
        }
        ui.add_space(8.);
        let rows = self.process_indices(s);
        if rows.is_empty() {
            ui.weak(if s.total == 0 {
                "Collecting processes…"
            } else {
                "No matching processes."
            });
            return;
        }
        table(ui, self.tab, &[0., 78., 96., 115., 126.])
            .header(32., |mut row| {
                for (i, name) in ["Name", "PID", "CPU", "Memory", "Disk I/O"]
                    .iter()
                    .enumerate()
                {
                    row.col(|ui| {
                        let active = self.sort.0 == i;
                        let response = ui.add(
                            Button::new(RichText::new(*name).strong().color(if active {
                                ACCENT
                            } else {
                                MUTED
                            }))
                            .frame(false),
                        );
                        if active {
                            let o = response.rect.right_center() + vec2(8., 0.);
                            let y = if self.sort.1 { 2. } else { -2. };
                            ui.painter().add(Shape::line(
                                vec![o + vec2(-4., -y), o + vec2(0., y), o + vec2(4., -y)],
                                Stroke::new(1.6, ACCENT),
                            ));
                        }
                        if response.clicked() {
                            self.sort = (i, if active { !self.sort.1 } else { i >= 2 });
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(30., rows.len(), |mut row| {
                    let p = &s.processes[rows[row.index()]];
                    row.set_selected(Some(p.key) == self.selected);
                    row.col(|ui| {
                        let initial = p.name.chars().next().unwrap_or('?').to_ascii_uppercase();
                        let color = [
                            ACCENT,
                            LILAC,
                            Color32::from_rgb(123, 184, 255),
                            Color32::from_rgb(244, 183, 114),
                            Color32::from_rgb(250, 147, 192),
                        ][initial as usize % 5];
                        let (r, _) = ui.allocate_exact_size(vec2(21., 21.), Sense::hover());
                        ui.painter().rect_filled(r, 5, color.gamma_multiply(0.15));
                        ui.painter().text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            initial,
                            FontId::proportional(12.),
                            color,
                        );
                        cell(ui, &p.name);
                    });
                    row.col(|ui| {
                        ui.colored_label(MUTED, p.key.pid.to_string());
                    });
                    row.col(|ui| {
                        if p.cpu > 0.1 {
                            let mut r = ui.max_rect().shrink2(vec2(0., 2.));
                            r.set_width(r.width() * p.cpu / 100.);
                            ui.painter().rect_filled(r, 3, ACCENT.gamma_multiply(0.22));
                        }
                        cell(ui, &format!("{:.1}%", p.cpu));
                    });
                    row.col(|ui| cell(ui, &bytes(p.memory)));
                    row.col(|ui| cell(ui, &format!("{}/s", bytes(p.disk))));
                    self.process_row(row.response(), p, s);
                })
            });
    }

    fn dispatch(&mut self, action: Action) {
        self.notice = None;
        self.busy = self.sender.send(action).is_ok();
        if !self.busy {
            self.notice = Some(Err("Action worker stopped.".into()))
        }
    }
    fn confirm(&mut self, ctx: &Context) {
        let Some(mut c) = self.pending.take() else {
            return;
        };
        let mut close = false;
        let response = Modal::new(Id::unique("confirmation")).show(ctx, |ui| {
            ui.set_width(410.);
            ui.heading(&c.title);
            ui.add_space(6.);
            ScrollArea::vertical().max_height(245.).show(ui, |ui| {
                ui.label(&c.message);
            });
            ui.separator();
            ui.horizontal(|ui| {
                close = ui
                    .button(if c.action.is_some() {
                        "Cancel"
                    } else {
                        "Close"
                    })
                    .clicked();
                if c.action.is_some()
                    && ui
                        .add(Button::new(RichText::new("Confirm").color(NAV)).fill(RED))
                        .clicked()
                    && let Some(action) = c.action.take()
                {
                    self.dispatch(action);
                    close = true;
                }
            });
        });
        if !close && !response.should_close() {
            self.pending = Some(c)
        }
    }
}

impl Manager {
    pub fn shows_inventory(&self) -> bool {
        matches!(self.tab, Tab::Services | Tab::Startup | Tab::Users)
    }

    pub fn receive(&mut self) {
        match self.rx.try_recv() {
            Ok(Ok(s)) => {
                self.rows = None;
                self.snapshot = s;
            }
            Ok(Err(e)) => self.notice = Some(Err(e)),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.notice = Some(Err("Collection stopped. Data may be stale.".into()))
            }
            _ => {}
        }
        match self.results.try_recv() {
            Ok(result) => {
                self.busy = false;
                self.notice = Some(result);
                let _ = self.refresh.send(());
            }
            Err(mpsc::TryRecvError::Disconnected) if self.busy => {
                self.busy = false;
                self.notice = Some(Err(
                    "Action worker stopped. Check the target's status.".into()
                ));
            }
            _ => {}
        }
        if let Ok(inv) = self.lists.try_recv() {
            self.inventory = inv
        }
    }

    pub fn render(&mut self, ui: &mut Ui) {
        self.receive();
        let inv = self.inventory.clone();
        let s = self.snapshot.clone();
        self.sidebar(ui);
        CentralPanel::default()
            .frame(Frame::NONE.inner_margin(22).fill(BG))
            .show(ui, |ui| {
                self.header(ui);
                if self.busy {
                    ui.label("Working…");
                }
                if let Some(result) = &self.notice {
                    let mut dismiss = false;
                    ui.horizontal_wrapped(|ui| {
                        dismiss = ui.small_button("Dismiss").clicked();
                        match result {
                            Ok(t) => ui.colored_label(ACCENT, t),
                            Err(t) => ui.colored_label(RED, t),
                        };
                    });
                    if dismiss {
                        self.notice = None
                    }
                }
                match self.tab {
                    Tab::Processes => self.processes(ui, &s),
                    Tab::Performance => performance::show(ui, &s),
                    Tab::Details => self.details(ui, &s),
                    Tab::History => self.history(ui, &s),
                    _ if !inv.ready => {
                        ui.label("Reading Windows settings…");
                    }
                    Tab::Startup => self.startup(ui, &inv),
                    Tab::Services => self.services(ui, &inv),
                    Tab::Users => self.users(ui, &s, &inv),
                }
            });
        self.confirm(ui.ctx());
        self.affinity(ui.ctx());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn all_tabs_render_at_minimum_size() {
        let ctx = Context::default();
        let mut app = Manager::new(&ctx, |_| {});
        app.snapshot = app
            .rx
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap();
        app.inventory = app.lists.recv_timeout(Duration::from_secs(30)).unwrap();
        let mut painter = crate::painter::Painter::default();
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for &(tab, _) in TABS {
                app.tab = tab;
                for _ in 0..2 {
                    let mut raw = RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 560.))),
                        ..Default::default()
                    };
                    raw.viewports
                        .get_mut(&ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(scale);
                    let frame = ctx.run_ui(raw, |ui| app.render(ui));
                    assert!(!frame.shapes.is_empty());
                    assert_eq!(frame.pixels_per_point, scale);
                    painter.check_frame(
                        frame,
                        &ctx,
                        (900. * scale) as usize,
                        (560. * scale) as usize,
                    );
                }
            }
        }
    }

    #[test]
    fn process_cache_tracks_filter_sort_and_snapshot_changes() {
        let ctx = Context::default();
        let mut app = Manager::new(&ctx, |_| {});
        let (tx, rx) = mpsc::channel();
        app.rx = rx;
        let mut snap = Snapshot::default();
        for (pid, name, memory) in [(1, "Zeta", 2), (2, "alpha", 1), (3, "Äpp", 0)] {
            snap.processes.push(Process {
                key: Key { pid, born: 1 },
                name: name.into(),
                memory,
                ..Default::default()
            });
        }
        tx.send(Ok(Arc::new(snap))).unwrap();
        app.receive();
        let rows = |app: &mut Manager| app.process_indices(&app.snapshot.clone());
        let all = rows(&mut app);
        assert!(Arc::ptr_eq(&all, &rows(&mut app)));
        assert_eq!(&*all, &[0, 1, 2]);
        app.sort = (0, false);
        assert_eq!(&*rows(&mut app), &[1, 0, 2]);
        app.filter = "ÄP".into();
        assert_eq!(&*rows(&mut app), &[2]);
        tx.send(Ok(Arc::default())).unwrap();
        app.receive();
        assert!(rows(&mut app).is_empty());
    }
    #[test]
    fn row_click_and_end_task_require_confirmation() {
        check_click(Tab::Processes, None);
        for tab in [Tab::Processes, Tab::Details] {
            check_click(tab, Some("End task"));
            check_click(tab, Some("End process tree"));
        }
    }

    fn check_click(tab: Tab, menu: Option<&str>) {
        let ctx = Context::default();
        let mut app = Manager::new(&ctx, |_| {});
        // Isolate the simulated clicks from the action worker and real processes.
        let (tx, actions) = mpsc::channel();
        app.sender = tx;
        let (_tx, rx) = mpsc::channel();
        app.rx = rx;
        let key = Key { pid: 101, born: 5 };
        app.tab = tab;
        app.snapshot = Arc::new(Snapshot {
            processes: vec![
                Process {
                    key,
                    name: "example.exe".into(),
                    memory: 200,
                    ..Default::default()
                },
                Process {
                    key: Key { pid: 102, born: 9 },
                    parent: Some(101),
                    name: "child.exe".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        let frame = |app: &mut Manager, events| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120., 740.))),
                    events,
                    ..Default::default()
                },
                |ui| app.render(ui),
            );
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    Shape::Text(t) => Some((
                        t.galley.text().to_string(),
                        t.visual_bounding_rect().center(),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let click = |app: &mut Manager, pos: Pos2, button| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        let positions = frame(&mut app, vec![]);
        let row = positions
            .iter()
            .find(|(name, _)| name == "example.exe")
            .unwrap()
            .1;
        if let Some(label) = menu {
            app.selected = Some(Key { pid: 102, born: 9 });
            click(&mut app, row, PointerButton::Secondary);
            assert_eq!(app.selected, Some(key));
            frame(&mut app, vec![]);
            let positions = frame(&mut app, vec![]);
            let item = positions
                .iter()
                .find(|(name, pos)| name == label && pos.y > row.y)
                .unwrap()
                .1;
            click(&mut app, item, PointerButton::Primary);
        } else {
            click(&mut app, row, PointerButton::Primary);
            assert_eq!(app.selected, Some(key));
            frame(&mut app, vec![]);
            click(&mut app, pos2(1060., 82.), PointerButton::Primary);
        }
        let Some(Action::End(targets)) = app.pending.as_ref().and_then(|p| p.action.as_ref())
        else {
            panic!("Missing confirmation for {tab:?} {menu:?}")
        };
        assert_eq!(targets.last().unwrap().key, key);
        assert_eq!(
            targets.len(),
            if menu == Some("End process tree") {
                2
            } else {
                1
            }
        );
        assert!(actions.try_recv().is_err());
    }
    #[test]
    fn unsafe_tree_has_no_confirmation_action() {
        let mut p = Process {
            key: Key { pid: 42, born: 1 },
            ..Default::default()
        };
        assert!(Confirm::end("End task", vec![p.clone()]).action.is_some());
        p.critical = true;
        assert!(Confirm::end("End tree", vec![p.clone()]).action.is_none());
        p.critical = false;
        p.key.born = 0;
        assert!(Confirm::end("End task", vec![p]).action.is_none());
    }
    #[test]
    fn process_filter_and_numeric_sort() {
        let a = Process {
            name: "Sample.exe".into(),
            key: Key { pid: 20, born: 1 },
            memory: 99,
            ..Default::default()
        };
        let b = Process {
            memory: 100,
            ..Default::default()
        };
        assert!(matches(&a, "sample") && matches(&a, "20") && !matches(&a, "abc"));
        assert!(compare(&a, &b, 3).is_lt());
        assert_eq!(bytes(1024), "1.0 KiB");
    }
}
