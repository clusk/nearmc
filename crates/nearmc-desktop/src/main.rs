//! nearmc-desktop: the file manager in its own window.
// A window program on Windows: no console window comes with it.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use nearmc_app::{App, Buffer, Config, Mouse, MouseKind, Options, Rect, Request, State};
use nearmc_core::{t, tf};
use nearmc_desktop::gpu::Gpu;
use nearmc_desktop::{FontConfig, Frame, GridRenderer, input};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId};

/// The longest the loop sleeps before polling the app again.
const POLL: Duration = Duration::from_millis(100);

fn main() -> Result<()> {
    let mut dirs = Vec::new();
    let config_path = Config::default_path();
    let config = config_path.as_deref().map_or_default(Config::load);
    nearmc_core::i18n::set_language(config.language.resolve());
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!(
                    "{}",
                    t!("nearmc-desktop [levý adresář] [pravý adresář]", "nearmc-desktop [left folder] [right folder]")
                );
                return Ok(());
            }
            Some("-V" | "--version") => {
                println!("nearmc-desktop {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => dirs.push(PathBuf::from(arg)),
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let absolute = |p: PathBuf| if p.is_absolute() { p } else { cwd.join(p) };
    let state = config_path.as_deref().map_or_default(|p| State::load(&State::path_beside(p)));
    let mut dirs = dirs.into_iter().map(absolute);
    // A window program is started from a menu or by a double click, where
    // the working directory is wherever the program file lies: without
    // folders on the command line the panels go where they were last time,
    // the first time to the home folder (`nearmc-desktop .` opens here).
    let home = home_dir().unwrap_or_else(|| cwd.clone());
    let left = dirs.next().or_else(|| State::restorable(state.left.as_ref())).unwrap_or_else(|| home.clone());
    let right = dirs.next().or_else(|| State::restorable(state.right.as_ref())).unwrap_or_else(|| left.clone());

    let event_loop = EventLoop::<()>::with_user_event().build().context("no windowing system")?;
    let proxy = event_loop.create_proxy();
    let mut desktop = Desktop::new(left, right, config_path, proxy);
    event_loop.run_app(&mut desktop).context("the window loop failed")?;
    if let Some(app) = &desktop.app {
        let _ = app.save_config();
    }
    Ok(())
}

struct Surface {
    window: Arc<Window>,
    target: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    renderer: GridRenderer,
}

struct Desktop {
    start: Option<(PathBuf, PathBuf, Option<PathBuf>)>,
    proxy: EventLoopProxy<()>,
    app: Option<App>,
    surface: Option<Surface>,
    modifiers: ModifiersState,
    /// The mouse position in cells.
    pointer: (u16, u16),
    buffer: Buffer,
}

impl Desktop {
    fn new(left: PathBuf, right: PathBuf, config_path: Option<PathBuf>, proxy: EventLoopProxy<()>) -> Self {
        Self {
            start: Some((left, right, config_path)),
            proxy,
            app: None,
            surface: None,
            modifiers: ModifiersState::empty(),
            pointer: (0, 0),
            buffer: Buffer::empty(Rect::new(0, 0, 1, 1)),
        }
    }

    fn open_window(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let attributes = Window::default_attributes()
            .with_title("nearmc")
            .with_inner_size(LogicalSize::new(1200.0, 760.0))
            .with_min_inner_size(LogicalSize::new(400.0, 240.0));
        let window = Arc::new(event_loop.create_window(attributes).context("cannot open a window")?);
        let instance = Gpu::instance();
        let surface = instance.create_surface(Arc::clone(&window)).context("no drawing surface")?;
        let gpu = Gpu::new(instance, Some(&surface)).context("no graphics adapter")?;
        let caps = surface.get_capabilities(&gpu.adapter);
        // A plain (non-sRGB) format takes the theme's colors as they are.
        let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).or(caps.formats.first().copied());
        let format = format.context("the surface has no format")?;
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: Vec::new(),
        };
        surface.configure(&gpu.device, &config);
        #[allow(clippy::cast_possible_truncation, reason = "display scales are small")]
        let scale = window.scale_factor() as f32;
        let renderer = GridRenderer::new(&gpu.device, format, FontConfig::default(), scale);
        self.surface = Some(Surface { window, target: surface, config, gpu, renderer });
        Ok(())
    }

    fn start_app(&mut self) {
        let Some((left, right, config_path)) = self.start.take() else { return };
        let proxy = self.proxy.clone();
        let waker: nearmc_app::Waker = Arc::new(move || {
            let _ = proxy.send_event(());
        });
        self.app = Some(App::new(Options { left, right, config_path, waker: Some(waker) }));
    }

    fn redraw(&self) {
        if let Some(s) = &self.surface {
            s.window.request_redraw();
        }
    }

    fn render(&mut self) {
        let (Some(s), Some(app)) = (&mut self.surface, &mut self.app) else { return };
        let target = (s.config.width, s.config.height);
        let (cols, rows) = s.renderer.grid(target);
        let area = Rect::new(0, 0, cols, rows);
        if self.buffer.area == area {
            self.buffer.reset();
        } else {
            self.buffer = Buffer::empty(area);
        }
        let cursor = app.render(area, &mut self.buffer);
        let texture = match s.target.get_current_texture() {
            Ok(texture) => texture,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                s.target.configure(&s.gpu.device, &s.config);
                s.window.request_redraw();
                return;
            }
            Err(_) => return,
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let frame = Frame { buffer: &self.buffer, cursor, target };
        s.renderer.prepare(&s.gpu.device, &s.gpu.queue, &frame);
        let mut encoder = s.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nearmc frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(s.renderer.clear_color(&self.buffer)),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            s.renderer.draw(&mut pass);
        }
        s.gpu.queue.submit([encoder.finish()]);
        s.window.pre_present_notify();
        texture.present();
    }

    /// Does what the app asked for; `false` means quit.
    fn fulfil(&mut self, request: Request) -> bool {
        let Some(app) = &mut self.app else { return true };
        match request {
            Request::Quit => return false,
            Request::Open(path) => open(&path),
            Request::Shell { .. } | Request::UserScreen { .. } | Request::View(_) | Request::Edit(_) => {
                app.notify(
                    t!("V okně zatím ne", "Not in the window yet"),
                    vec![
                        t!(
                            "Příkazy, shell a externí editor potřebují terminál.",
                            "Commands, the shell and an external editor need a terminal."
                        )
                        .to_string(),
                        t!("Zatím je spusťte z nearmc v terminálu.", "For now run them from nearmc in a terminal.")
                            .to_string(),
                    ],
                );
            }
        }
        true
    }

    fn pointer_cell(&self, position: PhysicalPosition<f64>) -> (u16, u16) {
        let Some(s) = &self.surface else { return (0, 0) };
        let m = s.renderer.metrics();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "window coordinates")]
        let cell = |v: f64, size: f32| u16::try_from((v.max(0.0) / f64::from(size)) as u32).unwrap_or(u16::MAX);
        (cell(position.x, m.width), cell(position.y, m.height))
    }
}

impl ApplicationHandler for Desktop {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.surface.is_some() {
            return;
        }
        if let Err(err) = self.open_window(event_loop) {
            eprintln!("nearmc-desktop: {err:#}");
            event_loop.exit();
            return;
        }
        self.start_app();
        self.redraw();
    }

    fn user_event(&mut self, _: &ActiveEventLoop, (): ()) {
        if let Some(app) = &mut self.app {
            app.poll();
        }
        self.redraw();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(app) = &mut self.app else { return };
        let changed = app.poll();
        let next = app.next_refresh().map_or(Instant::now() + POLL, |at| at.min(Instant::now() + POLL));
        if changed {
            self.redraw();
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(next));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(s) = &mut self.surface {
                    s.config.width = size.width.max(1);
                    s.config.height = size.height.max(1);
                    s.target.configure(&s.gpu.device, &s.config);
                }
                self.redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(s) = &mut self.surface {
                    #[allow(clippy::cast_possible_truncation, reason = "display scales are small")]
                    s.renderer.set_font(FontConfig::default(), scale_factor as f32);
                }
                self.redraw();
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let Some(key) = input::translate(&event, self.modifiers) else { return };
                let Some(app) = &mut self.app else { return };
                let outcome = app.handle_key(key);
                if let Some(request) = outcome.request
                    && !self.fulfil(request)
                {
                    event_loop.exit();
                    return;
                }
                self.redraw();
            }
            WindowEvent::CursorMoved { position, .. } => self.pointer = self.pointer_cell(position),
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => {
                let kind = match button {
                    MouseButton::Left => MouseKind::Left,
                    MouseButton::Right => MouseKind::Right,
                    _ => return,
                };
                self.mouse(kind, event_loop);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    #[allow(clippy::cast_possible_truncation, reason = "a scroll step")]
                    MouseScrollDelta::PixelDelta(p) => (p.y / 20.0) as f32,
                };
                let kind = if lines > 0.0 { MouseKind::ScrollUp } else { MouseKind::ScrollDown };
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a few steps")]
                for _ in 0..(lines.abs().round() as u32).clamp(1, 10) {
                    self.mouse(kind, event_loop);
                }
            }
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }
}

impl Desktop {
    fn mouse(&mut self, kind: MouseKind, event_loop: &ActiveEventLoop) {
        let Some(app) = &mut self.app else { return };
        let (x, y) = self.pointer;
        let outcome = app.handle_mouse(Mouse { kind, x, y });
        if let Some(request) = outcome.request
            && !self.fulfil(request)
        {
            event_loop.exit();
            return;
        }
        self.redraw();
    }
}

/// The user's home folder: `%USERPROFILE%` on Windows, `$HOME` elsewhere.
fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_dir())
}

/// Opens a file with the system's default application.
fn open(path: &Path) {
    let mut command = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    let spawned = command.arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Err(err) = spawned {
        eprintln!("{}", tf!("nearmc: nelze otevřít {}: {}", "nearmc: cannot open {}: {}", path.display(), err));
    }
}
