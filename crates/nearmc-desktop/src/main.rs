//! nearmc-desktop: the file manager in its own window.
// A window program on Windows: no console window comes with it.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use nearmc_app::{App, Buffer, Config, Key, KeyCode, Mods, Mouse, MouseKind, Options, Rect, Request, State};
use nearmc_core::{t, tf};
use nearmc_desktop::console::Console;
use nearmc_desktop::gpu::Gpu;
use nearmc_desktop::install;
use nearmc_desktop::smooth::{Region, Smoother};
use nearmc_desktop::terminal::{MouseButton as TermButton, SelectionKind};
use nearmc_desktop::{FontConfig, Frame, GridRenderer, input};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::{Icon, Window, WindowId};

/// Clicks closer together than this make a double (triple) click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// The user screen's key among the sliding regions (panels have hashes).
const CONSOLE_KEY: u64 = u64::MAX;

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
            Some(install::UNINSTALL_FLAG) => {
                install::uninstall();
                return Ok(());
            }
            Some(install::INSTALL_FLAG) => {
                let dir = install::install().map_err(anyhow::Error::msg)?;
                println!("{}", dir.display());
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
    /// The shell and its screen; shown instead of the panels when `console_shown`.
    console: Option<Console>,
    console_shown: bool,
    /// The `shell` setting the console was started with.
    shell_setting: String,
    smoother: Smoother,
    last_frame: Instant,
    /// The user screen's scroll position in the last frame: only a change
    /// of it slides (new output just appears).
    console_offset: usize,
    /// Wheel movement not yet a whole step (touchpads send pixels).
    wheel: f32,
    clipboard: Clipboard,
    /// The left button is down (a selection or a program's drag).
    left_down: bool,
    /// The last left click, for double and triple clicks: when, where, how
    /// many in a row.
    last_click: Option<(Instant, (u16, u16), u8)>,
}

/// The system clipboard, opened on first use and kept open: on X11 the
/// copied text lives as long as the program that offers it.
#[derive(Default)]
struct Clipboard(Option<arboard::Clipboard>);

impl Clipboard {
    fn open(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.0.is_none() {
            self.0 = arboard::Clipboard::new().ok();
        }
        self.0.as_mut()
    }

    fn get(&mut self) -> Option<String> {
        self.open()?.get_text().ok().filter(|text| !text.is_empty())
    }

    fn set(&mut self, text: String) {
        if let Some(clipboard) = self.open() {
            let _ = clipboard.set_text(text);
        }
    }
}

/// Ctrl+= (or Ctrl++) a point bigger, Ctrl+- smaller.
fn zoom_key(key: Key) -> Option<f32> {
    if !key.mods.ctrl || key.mods.alt {
        return None;
    }
    match key.code {
        KeyCode::Char('=' | '+') => Some(1.0),
        KeyCode::Char('-') => Some(-1.0),
        _ => None,
    }
}

/// Copy: Ctrl+Shift+C or Ctrl+Ins.
fn is_copy(key: Key) -> bool {
    let m = key.mods;
    m.ctrl
        && !m.alt
        && match key.code {
            KeyCode::Char('c') => m.shift,
            KeyCode::Insert => !m.shift,
            _ => false,
        }
}

/// Paste: Ctrl+Shift+V or Shift+Ins (and Ctrl+V on the panels).
fn is_paste(key: Key, plain_ctrl_v: bool) -> bool {
    let m = key.mods;
    (key.code == KeyCode::Char('v') && m.ctrl && !m.alt && (m.shift || plain_ctrl_v))
        || (key.code == KeyCode::Insert && m.shift && !m.ctrl && !m.alt)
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
            console: None,
            console_shown: false,
            shell_setting: String::new(),
            smoother: Smoother::default(),
            last_frame: Instant::now(),
            console_offset: 0,
            wheel: 0.0,
            clipboard: Clipboard::default(),
            left_down: false,
            last_click: None,
        }
    }

    fn open_window(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let icon = nearmc_desktop::icon::rgba().and_then(|(rgba, w, h)| Icon::from_rgba(rgba, w, h).ok());
        let attributes = Window::default_attributes()
            .with_title("nearmc")
            .with_window_icon(icon)
            .with_inner_size(LogicalSize::new(1200.0, 760.0))
            .with_min_inner_size(LogicalSize::new(400.0, 240.0));
        // Wayland's app id and X11's class: the desktop finds the
        // `.desktop` file (and the icon) by it.
        #[cfg(all(unix, not(target_os = "macos")))]
        let attributes = winit::platform::wayland::WindowAttributesExtWayland::with_name(
            attributes,
            nearmc_desktop::icon::APP_ID,
            "nearmc",
        );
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
        let app = App::new(Options { left: left.clone(), right, config_path, waker: Some(Arc::clone(&waker)) });
        // The shell starts right away, so that the first command does not
        // wait for its start-up files.
        let mut console = Console::new(app.shell(), self.grid(), Some(waker));
        console.start(&left);
        app.shell_setting().clone_into(&mut self.shell_setting);
        self.console = Some(console);
        let mut app = app;
        app.set_font_families(nearmc_desktop::font::monospace_families());
        // A downloaded exe on Windows offers to install itself.
        if !app.install_offer_declined()
            && let Some(offer) = install::offer()
        {
            let from = match &offer {
                install::Offer::Install => None,
                install::Offer::Update { from } => Some(from.as_str()),
            };
            app.offer_install(from, install::VERSION);
        }
        self.app = Some(app);
        self.apply_font();
        self.resize_console();
    }

    /// `[font]` from the settings, when it differs from what is drawn.
    fn apply_font(&mut self) {
        let (Some(app), Some(s)) = (&self.app, &mut self.surface) else { return };
        let settings = app.font();
        let family = settings.family.trim();
        let wanted = FontConfig {
            family: if family.is_empty() { FontConfig::default().family } else { family.to_string() },
            size: settings.size,
            line_height: settings.line_height,
        };
        if *s.renderer.font() == wanted {
            return;
        }
        let scale = s.renderer.scale();
        s.renderer.set_font(wanted, scale);
        self.resize_console();
        self.redraw();
    }

    /// The wheel: scrolling, with Ctrl the font size. Touchpads send pixels:
    /// they add up to whole steps of a row.
    fn wheel_moved(&mut self, delta: MouseScrollDelta, event_loop: &ActiveEventLoop) {
        let row = self.surface.as_ref().map_or(20.0, |s| s.renderer.metrics().height);
        #[allow(clippy::cast_possible_truncation, reason = "a scroll step")]
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => (p.y / f64::from(row)) as f32,
        };
        self.wheel += lines;
        let steps = self.wheel.trunc();
        if steps == 0.0 {
            return;
        }
        self.wheel -= steps;
        if self.modifiers.control_key() {
            self.zoom(steps.clamp(-4.0, 4.0));
            return;
        }
        if self.console_shown {
            self.console_wheel(steps);
            return;
        }
        let kind = if steps > 0.0 { MouseKind::ScrollUp } else { MouseKind::ScrollDown };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a few steps")]
        for _ in 0..(steps.abs() as u32).min(10) {
            self.mouse(kind, event_loop);
        }
    }

    /// Ctrl+= / Ctrl+- / Ctrl+wheel: a bigger or smaller font, kept.
    fn zoom(&mut self, steps: f32) {
        if let Some(app) = &mut self.app {
            app.zoom_font(steps);
        }
        self.apply_font();
    }

    /// The window's grid in cells.
    fn grid(&self) -> (u16, u16) {
        self.surface.as_ref().map_or((80, 24), |s| s.renderer.grid((s.config.width, s.config.height)))
    }

    fn resize_console(&mut self) {
        let (cols, rows) = self.grid();
        let Some(s) = &self.surface else { return };
        let m = s.renderer.metrics();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "cell sizes in pixels")]
        let cell_px = (m.width as u16, m.height as u16);
        if let Some(console) = &mut self.console {
            console.resize(cols, rows, cell_px);
        }
    }

    /// Takes in the shell's output; a finished command brings the panels back.
    fn pump_console(&mut self) {
        let (Some(console), Some(app)) = (&mut self.console, &mut self.app) else { return };
        // F9 → Shell: the new one starts in the active panel's folder.
        if app.shell_setting() != self.shell_setting {
            app.shell_setting().clone_into(&mut self.shell_setting);
            console.set_program(app.shell(), Some(&app.panel(app.active_side()).path.clone()));
        }
        let pumped = console.pump();
        let mut redraw = pumped.changed && self.console_shown;
        if let Some(cwd) = pumped.finished
            && self.console_shown
        {
            self.console_shown = false;
            app.after_shell(Some(&cwd));
            redraw = true;
        }
        if pumped.exited && self.console_shown {
            self.console_shown = false;
            app.after_external();
            redraw = true;
        }
        if redraw {
            self.redraw();
        }
    }

    /// A key while the user screen is shown: Ctrl+O at the prompt goes back
    /// to the panels, everything else goes to the shell.
    fn console_key(&mut self, key: Key) {
        let (Some(console), Some(app)) = (&mut self.console, &mut self.app) else { return };
        let selected = console.terminal().selection();
        // Ctrl+C copies while something is selected (else it interrupts).
        let ctrl_c = key.code == KeyCode::Char('c') && key.mods == Mods::CTRL;
        if is_copy(key) || (ctrl_c && selected.is_some()) {
            if let Some(text) = selected {
                self.clipboard.set(text);
                console.terminal_mut().select_clear();
            }
            self.redraw();
            return;
        }
        if is_paste(key, false) {
            if let Some(text) = self.clipboard.get() {
                let bytes = console.terminal().encode_paste(&text);
                console.terminal_mut().scroll_to_bottom();
                console.send(&bytes);
            }
            return;
        }
        console.terminal_mut().select_clear();
        let ctrl_o = key.code == KeyCode::Char('o') && key.mods.ctrl && !key.mods.alt;
        if ctrl_o && console.at_prompt() {
            self.console_shown = false;
            app.after_shell(console.cwd());
        } else {
            console.key(key);
        }
        self.redraw();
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
        let (cursor, regions) = match &self.console {
            Some(console) if self.console_shown => {
                let cursor = console.render(&mut self.buffer);
                let terminal = console.terminal();
                let offset = terminal.display_offset();
                let animate = offset != self.console_offset;
                self.console_offset = offset;
                (cursor, vec![Region { area, key: CONSOLE_KEY, top: terminal.top_line(), animate }])
            }
            _ => {
                let cursor = app.render(area, &mut self.buffer);
                let regions = app.scroll_regions();
                let regions =
                    regions.iter().map(|r| Region { area: r.area, key: r.key, top: r.top, animate: true }).collect();
                (cursor, regions)
            }
        };
        let now = Instant::now();
        let regions = if app.smooth_scroll() { regions } else { Vec::new() };
        let slides = self.smoother.update(&regions, &self.buffer, now.duration_since(self.last_frame));
        self.last_frame = now;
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
        let frame = Frame { buffer: &self.buffer, cursor, target, slides: &slides };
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
        // A slide goes on frame by frame.
        if self.smoother.moving() {
            s.window.request_redraw();
        }
    }

    /// Installs this program for the user and tells how it went.
    fn install(&mut self) {
        let Some(app) = &mut self.app else { return };
        match install::install() {
            Ok(dir) => app.inform(
                t!("Instalace", "Installation"),
                vec![
                    tf!("nearmc je nainstalovaný v {}.", "nearmc is installed in {}.", dir.display()),
                    t!(
                        "Spustíte ho z nabídky Start, v novém terminálu příkazem nearmc.",
                        "Start it from the Start menu, or with nearmc in a new terminal."
                    )
                    .to_string(),
                ],
            ),
            Err(err) => app.notify(
                t!("Instalace", "Installation"),
                vec![
                    err,
                    t!(
                        "Běží nainstalovaný nearmc? Zavřete ho a zkuste to znovu.",
                        "Is the installed nearmc running? Close it and try again."
                    )
                    .to_string(),
                ],
            ),
        }
    }

    /// Does what the app asked for; `false` means quit.
    fn fulfil(&mut self, request: Request) -> bool {
        match request {
            Request::Quit => return false,
            Request::Open(path) => open(&path),
            Request::Install => self.install(),
            Request::Copy(text) => self.clipboard.set(text),
            Request::Paste => {
                if let (Some(text), Some(app)) = (self.clipboard.get(), &mut self.app) {
                    app.paste(&text);
                }
            }
            Request::Shell { command, cwd } => self.in_console(&cwd, |c| c.run(&command, &cwd)),
            Request::UserScreen { cwd } => self.in_console(&cwd, |c| c.show(&cwd)),
            Request::Edit(path) => match external("VISUAL", "EDITOR") {
                Some(editor) => self.program_in_console(&editor, &path),
                None if cfg!(windows) => {
                    spawn_detached(Command::new("notepad.exe").arg(&path));
                }
                None => {
                    let editor = if which("mcedit") { "mcedit" } else { "nano" };
                    self.program_in_console(editor, &path);
                }
            },
            Request::View(path) => match external("PAGER", "PAGER") {
                Some(pager) => self.program_in_console(&pager, &path),
                None if cfg!(windows) => open(&path),
                None => self.program_in_console("less", &path),
            },
        }
        true
    }

    /// Shows the user screen after `act` has queued what the shell should
    /// do; a shell that cannot run says why instead.
    fn in_console(&mut self, cwd: &Path, act: impl FnOnce(&mut Console)) {
        let (Some(console), Some(app)) = (&mut self.console, &mut self.app) else { return };
        console.start(cwd);
        if let Some(why) = console.broken() {
            app.notify(t!("Shell", "Shell"), why.lines().map(String::from).collect());
            return;
        }
        act(console);
        self.console_shown = true;
    }

    /// Runs an editor or a pager on `path` on the user screen.
    fn program_in_console(&mut self, program: &str, path: &Path) {
        let Some(console) = &self.console else { return };
        let quoted = console.kind().map_or_else(|| path.display().to_string(), |k| k.quote(&path.to_string_lossy()));
        // PowerShell runs a program given by name with `&`.
        let call = if console.kind() == Some(nearmc_shell::ShellKind::PowerShell) { "& " } else { "" };
        let command = format!("{call}{program} {quoted}");
        let cwd = path.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        self.in_console(&cwd, |c| c.run(&command, &cwd));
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

    fn user_event(&mut self, event_loop: &ActiveEventLoop, (): ()) {
        if let Some(app) = &mut self.app {
            app.poll();
        }
        self.background_request(event_loop);
        self.pump_console();
        self.redraw();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.pump_console();
        // F9 → Font changes the settings; the window follows.
        self.apply_font();
        let Some(app) = &mut self.app else { return };
        let changed = app.poll();
        let next = app.next_refresh().map_or(Instant::now() + POLL, |at| at.min(Instant::now() + POLL));
        if self.background_request(event_loop) || changed {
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
                self.resize_console();
                self.redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(s) = &mut self.surface {
                    #[allow(clippy::cast_possible_truncation, reason = "display scales are small")]
                    s.renderer.set_font(s.renderer.font().clone(), scale_factor as f32);
                }
                self.resize_console();
                self.redraw();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                self.show_held();
            }
            WindowEvent::Focused(false) => {
                // Keys let go elsewhere never come back as released.
                self.modifiers = ModifiersState::empty();
                self.show_held();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let Some(key) = input::translate(&event, self.modifiers) else { return };
                if let Some(steps) = zoom_key(key) {
                    self.zoom(steps);
                    return;
                }
                if self.console_shown {
                    self.console_key(key);
                    return;
                }
                let Some(app) = &mut self.app else { return };
                if is_paste(key, true) {
                    if let Some(text) = self.clipboard.get() {
                        app.paste(&text);
                    }
                    self.redraw();
                    return;
                }
                let outcome = app.handle_key(key);
                if let Some(request) = outcome.request
                    && !self.fulfil(request)
                {
                    event_loop.exit();
                    return;
                }
                self.redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let cell = self.pointer_cell(position);
                let moved = cell != self.pointer;
                self.pointer = cell;
                if moved && self.console_shown && self.left_down {
                    self.console_drag();
                }
            }
            WindowEvent::MouseInput { state, button, .. } if self.console_shown => {
                self.console_mouse(button, state == ElementState::Pressed);
            }
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                self.left_down = false;
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => {
                let kind = match button {
                    MouseButton::Left => MouseKind::Left,
                    MouseButton::Right => MouseKind::Right,
                    _ => return,
                };
                self.mouse(kind, event_loop);
            }
            WindowEvent::MouseWheel { delta, .. } => self.wheel_moved(delta, event_loop),
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }
}

impl Desktop {
    /// The key bar shows the keys of the held modifiers (FAR).
    fn show_held(&mut self) {
        let mods = self.mods();
        if let Some(app) = &mut self.app
            && app.set_held(mods)
            && !self.console_shown
        {
            self.redraw();
        }
    }

    /// The held modifiers, as the app's keys have them.
    fn mods(&self) -> Mods {
        let m = self.modifiers;
        Mods { ctrl: m.control_key(), alt: m.alt_key(), shift: m.shift_key() }
    }

    /// A click on the user screen: for the program if it wants the mouse
    /// (Shift selects anyway), else selecting, copying and pasting.
    fn console_mouse(&mut self, button: MouseButton, pressed: bool) {
        let mods = self.mods();
        let (col, row) = self.pointer;
        if button == MouseButton::Left {
            self.left_down = pressed;
        }
        let Some(console) = &mut self.console else { return };
        if console.terminal().wants_mouse() && !mods.shift {
            let button = match button {
                MouseButton::Left => TermButton::Left,
                MouseButton::Middle => TermButton::Middle,
                MouseButton::Right => TermButton::Right,
                _ => return,
            };
            if let Some(bytes) = console.terminal().encode_mouse(button, pressed, false, col, row, mods) {
                console.send(&bytes);
            }
            return;
        }
        if !pressed {
            return;
        }
        match button {
            MouseButton::Left => {
                let now = Instant::now();
                let count = match self.last_click {
                    Some((at, cell, n)) if cell == (col, row) && now.duration_since(at) < DOUBLE_CLICK => n % 3 + 1,
                    _ => 1,
                };
                self.last_click = Some((now, (col, row), count));
                let kind = match count {
                    1 => SelectionKind::Chars,
                    2 => SelectionKind::Words,
                    _ => SelectionKind::Lines,
                };
                console.terminal_mut().select_start(col, row, kind);
            }
            // As in the Windows console: copy what is selected, else paste.
            MouseButton::Right => match console.terminal().selection() {
                Some(text) => {
                    self.clipboard.set(text);
                    console.terminal_mut().select_clear();
                }
                None => self.paste_into_console(),
            },
            MouseButton::Middle => self.paste_into_console(),
            _ => return,
        }
        self.redraw();
    }

    /// The mouse moved with the left button down.
    fn console_drag(&mut self) {
        let mods = self.mods();
        let (col, row) = self.pointer;
        let Some(console) = &mut self.console else { return };
        let terminal = console.terminal();
        if terminal.wants_mouse() && !mods.shift {
            if terminal.wants_drags()
                && let Some(bytes) = terminal.encode_mouse(TermButton::Left, true, true, col, row, mods)
            {
                console.send(&bytes);
            }
            return;
        }
        console.terminal_mut().select_to(col, row);
        self.redraw();
    }

    fn console_wheel(&mut self, lines: f32) {
        let mods = self.mods();
        let (col, row) = self.pointer;
        let Some(console) = &mut self.console else { return };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a few steps")]
        let steps = (lines.abs().round() as u32).clamp(1, 10);
        let terminal = console.terminal();
        if terminal.wants_mouse() && !mods.shift {
            let button = if lines > 0.0 { TermButton::WheelUp } else { TermButton::WheelDown };
            if let Some(bytes) = terminal.encode_mouse(button, true, false, col, row, mods) {
                for _ in 0..steps {
                    console.send(&bytes);
                }
            }
            return;
        }
        if terminal.wheel_as_arrows() {
            let code = if lines > 0.0 { KeyCode::Up } else { KeyCode::Down };
            for _ in 0..steps * 3 {
                console.key(Key::plain(code));
            }
            return;
        }
        #[allow(clippy::cast_possible_wrap, reason = "a few steps")]
        let delta = steps as i32 * 3;
        console.scroll(if lines > 0.0 { delta } else { -delta });
        self.redraw();
    }

    fn paste_into_console(&mut self) {
        let Some(text) = self.clipboard.get() else { return };
        let Some(console) = &mut self.console else { return };
        let bytes = console.terminal().encode_paste(&text);
        console.terminal_mut().scroll_to_bottom();
        console.send(&bytes);
    }

    /// Fulfils what background work asked for; true when there was something.
    fn background_request(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let Some(request) = self.app.as_mut().and_then(App::take_request) else { return false };
        if !self.fulfil(request) {
            event_loop.exit();
        }
        true
    }

    fn mouse(&mut self, kind: MouseKind, event_loop: &ActiveEventLoop) {
        if self.console_shown {
            return;
        }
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

/// The program an environment variable names (`VISUAL`, then `EDITOR`).
fn external(first: &str, second: &str) -> Option<String> {
    [first, second].into_iter().find_map(|var| std::env::var(var).ok().filter(|v| !v.trim().is_empty()))
}

/// Whether `program` is on `PATH`.
fn which(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

/// Starts a program that lives on its own (a window of its own), without
/// a console window flashing up on Windows.
fn spawn_detached(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    if let Err(err) = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        eprintln!("nearmc: {err}");
    }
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
    spawn_detached(command.arg(path));
}
