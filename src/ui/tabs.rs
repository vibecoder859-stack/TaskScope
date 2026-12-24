use super::*;
use crate::{
    actions::{PRIORITIES, services::Operation},
    data::{Inventory, startup::Startup},
};
use std::borrow::Cow;

#[derive(Default)]
pub(super) struct Selection {
    service: Option<String>,
    startup: Option<Startup>,
    affinity: Option<(Process, usize, usize)>,
}

fn grid<'a, T, const N: usize>(
    ui: &mut Ui,
    tab: Tab,
    headers: &[(&str, f32); N],
    items: &'a [T],
    selected: impl Fn(&T) -> bool,
    values: impl Fn(&'a T) -> [Cow<'a, str>; N],
) -> Option<usize> {
    grid_rows(ui, tab, headers, items, selected, values, |_, _| {})
}

fn grid_rows<'a, T, const N: usize>(
    ui: &mut Ui,
    tab: Tab,
    headers: &[(&str, f32); N],
    items: &'a [T],
    selected: impl Fn(&T) -> bool,
    values: impl Fn(&'a T) -> [Cow<'a, str>; N],
    mut interact: impl FnMut(&T, Response),
) -> Option<usize> {
    ui.add_space(6.);
    let mut clicked = None;
    if items.is_empty() {
        ui.weak("No items to display.");
        return None;
    }
    let widths = headers.map(|(_, w)| w);
    table(ui, tab, &widths)
        .header(30., |mut row| {
            for (title, _) in headers {
                row.col(|ui| {
                    ui.label(RichText::new(*title).color(MUTED).strong());
                });
            }
        })
        .body(|body| {
            body.rows(29., items.len(), |mut row| {
                let i = row.index();
                let item = &items[i];
                row.set_selected(selected(item));
                for value in values(item) {
                    row.col(|ui| cell(ui, if value.is_empty() { "—" } else { &value }));
                }
                interact(item, row.response());
                if row.response().clicked() {
                    clicked = Some(i)
                }
            })
        });
    clicked
}

fn priority(value: u32) -> &'static str {
    PRIORITIES
        .iter()
        .find(|(_, class)| class.0 == value)
        .map_or(
            if value == 256 {
                "Real time"
            } else {
                "Unavailable"
            },
            |(name, _)| *name,
        )
}

impl Manager {
    pub(super) fn details(&mut self, ui: &mut Ui, s: &Snapshot) {
        let selected = s.processes.iter().find(|p| Some(p.key) == self.selected);
        ui.horizontal(|ui| {
            self.search(ui, "Name, PID, user or path");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let enabled =
                    selected.is_some_and(|p| !p.critical && p.key.born != 0) && !self.busy;
                let available = selected
                    .and_then(|p| p.affinity)
                    .is_some_and(|(_, a)| a != 0);
                if ui
                    .add_enabled(enabled && available, Button::new("CPU affinity"))
                    .clicked()
                    && let Some(p) = selected
                    && let Some((mask, allowed)) = p.affinity
                {
                    self.selection.affinity = Some((p.clone(), mask, allowed));
                }
                ui.add_enabled_ui(enabled, |ui| {
                    ui.menu_button("Set priority", |ui| {
                        let Some(p) = selected else { return };
                        for (i, (name, class)) in PRIORITIES.iter().enumerate() {
                            if ui.selectable_label(p.priority == class.0, *name).clicked() {
                                let warning = "High priority can make other apps less responsive.";
                                self.pending = Some(Confirm {
                                    title: "Change priority".into(),
                                    message: format!(
                                        "Set {} (PID {}) to {name}? {warning}",
                                        p.name, p.key.pid
                                    ),
                                    action: Some(Action::Priority(p.clone(), i)),
                                });
                                ui.close();
                            }
                        }
                    });
                });
            });
        });
        if let Some(p) = selected {
            if p.critical {
                ui.colored_label(RED, "Critical or protected process. Changes are blocked.");
            } else if p.key.born == 0 {
                ui.colored_label(
                    RED,
                    "Process unavailable. Administrator rights may be required.",
                );
            } else {
                let mask = p.affinity.map_or("Unavailable".into(), |(m, _)| {
                    format!("{} logical CPUs", m.count_ones())
                });
                ui.label(format!(
                    "Priority   {}      ·      Affinity   {mask}",
                    priority(p.priority)
                ));
            }
            for (name, value) in [("Path", &p.path), ("Command", &p.command)] {
                ui.horizontal(|ui| {
                    ui.strong(name);
                    if !value.is_empty() && ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(value.to_string())
                    }
                    cell(
                        ui,
                        if value.is_empty() {
                            "Unavailable"
                        } else {
                            value
                        },
                    );
                });
            }
        } else {
            ui.weak("Select a process to change its settings. A dash indicates unavailable data.");
        }
        let rows = self.process_indices(s);
        let key = self.selected;
        grid_rows(
            ui,
            self.tab,
            &[
                ("Name", 0.),
                ("PID", 62.),
                ("Status", 80.),
                ("User", 105.),
                ("Path", 0.),
                ("Command line", 0.),
            ],
            &rows,
            |&i| Some(s.processes[i].key) == key,
            |&i| {
                let p = &s.processes[i];
                [
                    p.name.as_ref().into(),
                    p.key.pid.to_string().into(),
                    "Runnable".into(),
                    p.user.as_ref().into(),
                    p.path.as_ref().into(),
                    p.command.as_ref().into(),
                ]
            },
            |&i, r| self.process_row(r, &s.processes[i], s),
        );
    }

    pub(super) fn affinity(&mut self, ctx: &Context) {
        let Some((p, mut mask, allowed)) = self.selection.affinity.take() else {
            return;
        };
        let mut close = false;
        let result = Modal::new(Id::unique("cpu-affinity")).show(ctx, |ui| {
            ui.set_width(398.);
            ui.heading("CPU affinity");
            ui.label(format!("{}   ·   PID {}", p.name, p.key.pid));
            ui.horizontal(|ui| {
                if ui.button("Select all").clicked() {
                    mask = allowed
                }
                if ui.button("Clear").clicked() {
                    mask = 0
                }
            });
            ScrollArea::vertical().max_height(235.).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for i in 0..usize::BITS {
                        let bit = 1usize << i;
                        if allowed & bit != 0 {
                            let mut on = mask & bit != 0;
                            if ui.checkbox(&mut on, format!("CPU {i}")).changed() {
                                mask ^= bit
                            }
                        }
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                close = ui.button("Cancel").clicked();
                if ui
                    .add_enabled(mask != 0, Button::new("Apply affinity"))
                    .clicked()
                {
                    self.dispatch(Action::Affinity(p.clone(), mask));
                    close = true;
                }
            });
        });
        if !close && !result.should_close() {
            self.selection.affinity = Some((p, mask, allowed))
        }
    }

    pub(super) fn services(&mut self, ui: &mut Ui, inv: &Inventory) {
        if let Some(e) = &inv.service_error {
            ui.colored_label(RED, e);
            return;
        }
        let current = inv
            .services
            .iter()
            .find(|v| self.selection.service.as_ref() == Some(&v.name));
        ui.horizontal(|ui| {
            self.search(ui, "Search services");
            for op in [Operation::Start, Operation::Stop, Operation::Restart] {
                let enabled = current.is_some_and(|s| {
                    if op == Operation::Start {
                        s.stopped
                    } else {
                        s.stoppable
                    }
                });
                if ui
                    .add_enabled(enabled && !self.busy, Button::new(format!("{op:?}")))
                    .clicked()
                    && let Some(s) = current
                {
                    let warning = "This can interrupt dependent apps or Windows features.";
                    self.pending = Some(Confirm {
                        title: format!("{op:?} service?"),
                        message: format!(
                            "{op:?} {} ({})? {warning} Administrator rights may be required.",
                            s.display, s.name
                        ),
                        action: Some(Action::Service(s.name.clone(), op)),
                    });
                }
            }
        });
        ui.weak("Windows may require administrator rights. Only services accepting stop can be restarted.");
        let q = self.filter.trim().to_lowercase();
        let rows: Vec<_> = inv
            .services
            .iter()
            .filter(|v| contains(&v.name, &q) || contains(&v.display, &q))
            .collect();
        if let Some(i) = grid(
            ui,
            self.tab,
            &[
                ("Service name", 0.),
                ("Display name", 0.),
                ("PID", 77.),
                ("Status", 108.),
            ],
            &rows,
            |v| self.selection.service.as_ref() == Some(&v.name),
            |v| {
                [
                    v.name.as_str().into(),
                    v.display.as_str().into(),
                    if v.pid == 0 {
                        "".into()
                    } else {
                        v.pid.to_string().into()
                    },
                    v.state.into(),
                ]
            },
        ) {
            self.selection.service = Some(rows[i].name.clone());
        }
    }

    pub(super) fn startup(&mut self, ui: &mut Ui, inv: &Inventory) {
        let current = inv
            .startup
            .iter()
            .find(|v| self.selection.startup.as_ref() == Some(v));
        ui.horizontal(|ui| {
            self.search(ui, "Search startup apps");
            let state = current.and_then(Startup::enabled);
            let verb = if state == Some(true) {
                "Disable"
            } else {
                "Enable"
            };
            if ui
                .add_enabled(state.is_some() && !self.busy, Button::new(verb))
                .clicked()
                && let Some(v) = current
            {
                self.pending = Some(Confirm {
                    title: format!("{verb} startup item?"),
                    message: format!(
                        "{verb} {} for future sign-ins?\n\n{}  ·  {}\n{}{}",
                        v.name,
                        v.scope(),
                        v.source_name(),
                        v.command,
                        if v.machine {
                            "\n\nThis affects all users and may require administrator rights."
                        } else {
                            ""
                        }
                    ),
                    action: Some(Action::Startup(v.clone())),
                });
            }
        });
        ui.weak(
            "Run entries and Startup folders. All-user changes may require administrator rights.",
        );
        for error in &inv.startup_errors {
            ui.colored_label(RED, error);
        }
        let q = self.filter.trim().to_lowercase();
        let rows: Vec<_> = inv
            .startup
            .iter()
            .filter(|v| contains(&v.name, &q) || contains(&v.command, &q))
            .collect();
        if let Some(i) = grid(
            ui,
            self.tab,
            &[
                ("Name", 0.),
                ("Status", 86.),
                ("Scope", 100.),
                ("Source", 105.),
                ("Command or file", 0.),
            ],
            &rows,
            |v| self.selection.startup.as_ref() == Some(*v),
            |v| {
                [
                    v.name.as_str().into(),
                    match v.enabled() {
                        Some(true) => "Enabled",
                        Some(false) => "Disabled",
                        None => "Unknown",
                    }
                    .into(),
                    v.scope().into(),
                    v.source_name().into(),
                    v.command.as_str().into(),
                ]
            },
        ) {
            self.selection.startup = Some(rows[i].clone());
        }
    }

    pub(super) fn users(&self, ui: &mut Ui, s: &Snapshot, inv: &Inventory) {
        if let Some(e) = &inv.session_error {
            ui.colored_label(RED, e);
            return;
        }
        ui.weak("Resource totals for processes Windows can associate with each signed-in session.");
        grid(
            ui,
            self.tab,
            &[
                ("User", 0.),
                ("ID", 45.),
                ("State", 106.),
                ("Processes", 75.),
                ("CPU", 65.),
                ("Memory", 96.),
                ("Disk I/O", 109.),
            ],
            &inv.sessions,
            |_| false,
            |v| {
                let mut count = 0;
                let mut cpu = 0.;
                let mut memory = 0;
                let mut disk = 0;
                for p in s.processes.iter().filter(|p| p.session == Some(v.id)) {
                    count += 1;
                    cpu += p.cpu;
                    memory += p.memory;
                    disk += p.disk;
                }
                [
                    v.name.as_str().into(),
                    v.id.to_string().into(),
                    v.state.into(),
                    count.to_string().into(),
                    format!("{cpu:.1}%").into(),
                    bytes(memory).into(),
                    format!("{}/s", bytes(disk)).into(),
                ]
            },
        );
    }

    pub(super) fn history(&mut self, ui: &mut Ui, s: &Snapshot) {
        ui.horizontal(|ui| self.search(ui, "Search app history"));
        ui.weak("Measured since launch, grouped by executable. Includes apps that have closed.");
        let q = self.filter.trim().to_lowercase();
        let rows: Vec<_> = s.history.iter().filter(|v| contains(&v.name, &q)).collect();
        grid(
            ui,
            self.tab,
            &[
                ("Application", 0.),
                ("CPU time", 99.),
                ("Peak memory", 105.),
                ("Read", 108.),
                ("Written", 108.),
            ],
            &rows,
            |_| false,
            |v| {
                [
                    v.name.as_ref().into(),
                    format!("{:.2} s", v.cpu_ms as f64 / 1000.).into(),
                    bytes(v.peak).into(),
                    bytes(v.read).into(),
                    bytes(v.written).into(),
                ]
            },
        );
    }
}
