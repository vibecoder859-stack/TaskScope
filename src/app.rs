#![windows_subsystem = "windows"]

mod actions;
mod data;
mod painter;
mod ui;

use egui::{Context, ViewportId};
use egui_winit::{State, accesskit_winit};
use std::time::{Duration, Instant};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::{Icon, Window, WindowId},
};

enum Wake {
    Repaint(Instant, u64),
    Access(accesskit_winit::Event),
    Sample,
    Inventory,
    Action,
}
impl From<accesskit_winit::Event> for Wake {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Access(event)
    }
}

struct Desktop {
    proxy: EventLoopProxy<Wake>,
    view: Option<View>,
    deadline: Option<Instant>,
}

struct View {
    input: State,
    window: Window,
    manager: ui::Manager,
    painter: painter::Painter,
    frame_period: Duration,
    next_frame: Instant,
}

fn refresh_period(window: &Window) -> Duration {
    window
        .current_monitor()
        .and_then(|m| m.refresh_rate_millihertz())
        .filter(|&hz| hz > 0)
        .map_or(Duration::ZERO, |hz| {
            Duration::from_secs_f64(1000. / f64::from(hz))
        })
}

impl ApplicationHandler<Wake> for Desktop {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        let icon = Icon::from_rgba(
            include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba")).to_vec(),
            64,
            64,
        )
        .ok();
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("TaskScope · Task Manager")
                    .with_window_icon(icon)
                    .with_visible(false)
                    .with_inner_size(LogicalSize::new(1120., 740.))
                    .with_min_inner_size(LogicalSize::new(900., 560.)),
            )
            .expect("create TaskScope window");
        let ctx = Context::default();
        let mut input = State::new(
            ctx.clone(),
            ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(2048),
        );
        input.init_accesskit(event_loop, &window, self.proxy.clone());
        let proxy = self.proxy.clone();
        ctx.set_request_repaint_callback(move |req| {
            if let Some(at) = Instant::now().checked_add(req.delay) {
                let _ = proxy.send_event(Wake::Repaint(at, req.current_cumulative_pass_nr));
            }
        });
        let proxy = self.proxy.clone();
        let manager = ui::Manager::new(&ctx, move |event| {
            let _ = proxy.send_event(event);
        });
        window.set_visible(true);
        window.request_redraw();
        self.view = Some(View {
            frame_period: refresh_period(&window),
            next_frame: Instant::now(),
            input,
            window,
            manager,
            painter: Default::default(),
        });
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: Wake) {
        let Some(view) = &mut self.view else { return };
        match event {
            Wake::Sample | Wake::Inventory | Wake::Action => {
                // Drain even while minimized. A restore should show the newest
                // sample, and must never block the inventory worker.
                let visible = !matches!(event, Wake::Inventory) || view.manager.shows_inventory();
                view.manager.receive();
                if visible && view.window.is_minimized() != Some(true) {
                    view.window.request_redraw();
                }
            }
            Wake::Repaint(at, pass) => {
                if pass + 1 >= view.input.egui_ctx().cumulative_pass_nr() {
                    // GDI has no blocking swap like the old OpenGL path. Pace
                    // animation callbacks to the display without stalling input.
                    let at = at.max(view.next_frame);
                    self.deadline = Some(self.deadline.map_or(at, |d| d.min(at)));
                }
            }
            Wake::Access(event) => {
                use accesskit_winit::WindowEvent::*;
                match event.window_event {
                    InitialTreeRequested => view.input.egui_ctx().enable_accesskit(),
                    ActionRequested(r) => view.input.on_accesskit_action_request(r),
                    AccessibilityDeactivated => view.input.egui_ctx().disable_accesskit(),
                }
                view.window.request_redraw();
            }
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(view) = &self.view else { return };
        if let Some(at) = self.deadline {
            if at > Instant::now() {
                event_loop.set_control_flow(ControlFlow::WaitUntil(at));
                return;
            }
            self.deadline = None;
            if view.window.is_minimized() != Some(true) {
                view.window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(view) = &mut self.view else { return };
        let window = &view.window;
        let response = view.input.on_window_event(window, &event);
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                if window.is_minimized() == Some(true) {
                    return;
                }
                self.deadline = None;
                view.next_frame = Instant::now() + view.frame_period;
                let ctx = view.input.egui_ctx().clone();
                let mut raw = view.input.take_egui_input(window);
                egui_winit::update_viewport_info(
                    raw.viewports.entry(ViewportId::ROOT).or_default(),
                    &ctx,
                    window,
                    false,
                );
                let out = ctx.run_ui(raw, |ui| view.manager.render(ui));
                view.input.handle_platform_output_with_event_loop(
                    window,
                    event_loop,
                    out.platform_output,
                );
                let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
                view.painter
                    .paint(window, out.pixels_per_point, &meshes, out.textures_delta);
            }
            WindowEvent::CursorMoved { .. } if response.repaint => {
                self.deadline = Some(
                    self.deadline
                        .map_or(view.next_frame, |d| d.min(view.next_frame)),
                );
            }
            WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => {
                view.frame_period = refresh_period(window);
                if response.repaint {
                    window.request_redraw();
                }
            }
            _ if response.repaint => window.request_redraw(),
            _ => {}
        }
    }
}

fn main() -> Result<(), winit::error::EventLoopError> {
    let event_loop = EventLoop::<Wake>::with_user_event().build()?;
    let mut desktop = Desktop {
        proxy: event_loop.create_proxy(),
        view: None,
        deadline: None,
    };
    event_loop.run_app(&mut desktop)
}
