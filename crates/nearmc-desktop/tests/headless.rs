//! Draws the app into a texture (a GPU, or a software adapter where there
//! is none) and checks the pixels. Skipped where no adapter exists at all.
//! With `NEARMC_SHOT=file.png` the frame is also saved as a picture.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::many_single_char_names, reason = "test")]

use std::path::Path;
use std::time::{Duration, Instant};

use nearmc_app::{App, Buffer, Options, Rect};
use nearmc_desktop::gpu::Gpu;
use nearmc_desktop::{FontConfig, Frame, GridRenderer};

fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.busy() && Instant::now() < deadline {
        app.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    app.poll();
}

/// One GPU test at a time: software drivers (llvmpipe) crash when two
/// threads set up devices at once.
static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu_lock() -> std::sync::MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn save_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(rgba).unwrap();
}

#[test]
fn draws_the_panels() {
    let _gpu = gpu_lock();
    let Some(gpu) = Gpu::new(Gpu::instance(), None) else {
        eprintln!("no adapter, skipped");
        return;
    };
    eprintln!("adapter: {:?}", gpu.adapter.get_info().name);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("alpha")).unwrap();
    std::fs::write(dir.path().join("notes.txt"), "hello").unwrap();
    let options =
        Options { left: dir.path().to_path_buf(), right: dir.path().to_path_buf(), config_path: None, waker: None };
    let mut app = App::new(options);
    settle(&mut app);

    let mut renderer =
        GridRenderer::new(&gpu.device, nearmc_desktop::gpu::OFFSCREEN_FORMAT, FontConfig::default(), 1.0);
    let m = renderer.metrics();
    let (cols, rows) = (100u16, 30u16);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let target = ((f32::from(cols) * m.width) as u32, (f32::from(rows) * m.height) as u32);
    assert_eq!(renderer.grid(target), (cols, rows));
    let mut buffer = Buffer::empty(Rect::new(0, 0, cols, rows));
    let cursor = app.render(buffer.area, &mut buffer);
    let pixels = gpu.render_offscreen(&mut renderer, &Frame { buffer: &buffer, cursor, target, slides: &[] });
    if let Some(path) = std::env::var_os("NEARMC_SHOT") {
        save_png(Path::new(&path), target.0, target.1, &pixels);
    }
    let pixel = |x: u32, y: u32| {
        let i = ((y * target.0 + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    // Each cell's background is the buffer's color.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let center =
        |cx: u16, cy: u16| (((f32::from(cx) + 0.5) * m.width) as u32, ((f32::from(cy) + 0.5) * m.height) as u32);
    for (cx, cy) in [(20, 10), (70, 15)] {
        let cell = &buffer[(cx, cy)];
        assert_eq!(cell.symbol(), " ");
        let ratatui_core::style::Color::Rgb(r, g, b) = cell.bg else { panic!("{:?}", cell.bg) };
        let (x, y) = center(cx, cy);
        assert_eq!(pixel(x, y), [r, g, b], "cell {cx},{cy}");
    }
    // Text shows: the cell with "a" of "alpha" has pixels of its color.
    let row = (0..rows).find(|y| (0..cols).any(|x| buffer[(x, *y)].symbol() == "a")).unwrap();
    let col = (0..cols).find(|x| buffer[(*x, row)].symbol() == "a").unwrap();
    let ratatui_core::style::Color::Rgb(r, g, b) = buffer[(col, row)].fg else { panic!() };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (x0, y0) = ((f32::from(col) * m.width) as u32, (f32::from(row) * m.height) as u32);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let inked =
        (0..m.height as u32).flat_map(|dy| (0..m.width as u32).map(move |dx| (x0 + dx, y0 + dy))).any(|(x, y)| {
            let p = pixel(x, y);
            p[0].abs_diff(r) < 40 && p[1].abs_diff(g) < 40 && p[2].abs_diff(b) < 40
        });
    assert!(inked, "the letter is drawn");
    // Frame lines are continuous: no gaps between the cells of a line.
    // The longest run of `─` cells on the screen (titles cut the borders).
    let (mut border_row, mut start, mut end) = (0u16, 0u16, 0u16);
    for y in 0..rows {
        let mut run = None::<u16>;
        for x in 0..cols {
            if buffer[(x, y)].symbol() == "─" {
                let from = *run.get_or_insert(x);
                if x - from > end - start {
                    (border_row, start, end) = (y, from, x);
                }
            } else {
                run = None;
            }
        }
    }
    assert!(end > start + 3, "{start}..{end}");
    let ratatui_core::style::Color::Rgb(r, g, b) = buffer[(start, border_row)].fg else { panic!() };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let top = (f32::from(border_row) * m.height) as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let line_y = (top..top + m.height as u32).find(|dy| {
        let p = pixel(((f32::from(start) + 0.5) * m.width) as u32, *dy);
        p[0].abs_diff(r) < 8 && p[1].abs_diff(g) < 8 && p[2].abs_diff(b) < 8
    });
    let line_y = line_y.expect("the line is drawn");
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let gaps = ((f32::from(start) * m.width) as u32..(f32::from(end + 1) * m.width) as u32).filter(|x| {
        let p = pixel(*x, line_y);
        !(p[0].abs_diff(r) < 8 && p[1].abs_diff(g) < 8 && p[2].abs_diff(b) < 8)
    });
    assert_eq!(gaps.count(), 0, "no gaps between the cells of a line");
}

/// The user screen: a real shell's output, colors included, drawn like
/// the panels.
#[test]
fn draws_the_user_screen() {
    use nearmc_desktop::console::Console;

    let program = nearmc_shell::default_program();
    if nearmc_shell::ShellKind::of(&program).is_none() {
        eprintln!("{} cannot be followed, skipped", program.display());
        return;
    }
    let _gpu = gpu_lock();
    let Some(gpu) = Gpu::new(Gpu::instance(), None) else {
        eprintln!("no adapter, skipped");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (cols, rows) = (80u16, 12u16);
    let mut console = Console::new(program, (cols, rows), None);
    console.start(dir.path());
    // Red text by an escape sequence, in any of the shells.
    let command = if cfg!(windows) {
        "Write-Host -ForegroundColor Red nearmc-cervena"
    } else {
        "printf '\\033[31mnearmc-cervena\\033[0m\\n'"
    };
    console.run(command, dir.path());
    let deadline = Instant::now() + Duration::from_secs(20);
    while !console.screen_text().contains("nearmc-cervena") || !console.at_prompt() {
        let _ = console.pump();
        assert!(Instant::now() < deadline, "{}", console.screen_text());
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut renderer =
        GridRenderer::new(&gpu.device, nearmc_desktop::gpu::OFFSCREEN_FORMAT, FontConfig::default(), 1.0);
    let m = renderer.metrics();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let target = ((f32::from(cols) * m.width) as u32, (f32::from(rows) * m.height) as u32);
    let mut buffer = Buffer::empty(Rect::new(0, 0, cols, rows));
    let cursor = console.render(&mut buffer);
    let pixels = gpu.render_offscreen(&mut renderer, &Frame { buffer: &buffer, cursor, target, slides: &[] });
    if let Some(path) = std::env::var_os("NEARMC_SHOT_CONSOLE") {
        save_png(Path::new(&path), target.0, target.1, &pixels);
    }
    // The word is drawn in red somewhere.
    let red = pixels.as_chunks::<4>().0.iter().any(|p| p[0] > 150 && p[1] < 100 && p[2] < 100);
    assert!(red, "red text");
}

/// Smooth scrolling: half way through a slide the list sits between two
/// rows, clipped to the list; the frame around it stays put.
#[test]
fn slides_the_list() {
    use nearmc_app::{Key, KeyCode};
    use nearmc_desktop::smooth::{Region, Smoother};

    let _gpu = gpu_lock();
    let Some(gpu) = Gpu::new(Gpu::instance(), None) else {
        eprintln!("no adapter, skipped");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    for i in 0..80 {
        std::fs::write(dir.path().join(format!("soubor-{i:02}.txt")), "x").unwrap();
    }
    let options =
        Options { left: dir.path().to_path_buf(), right: dir.path().to_path_buf(), config_path: None, waker: None };
    let mut app = App::new(options);
    settle(&mut app);
    let mut renderer =
        GridRenderer::new(&gpu.device, nearmc_desktop::gpu::OFFSCREEN_FORMAT, FontConfig::default(), 1.0);
    let m = renderer.metrics();
    let (cols, rows) = (100u16, 30u16);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let target = ((f32::from(cols) * m.width) as u32, (f32::from(rows) * m.height) as u32);
    let mut smooth = Smoother::default();
    let mut frame = |app: &mut App, smooth: &mut Smoother, elapsed: Duration| {
        let mut buffer = Buffer::empty(Rect::new(0, 0, cols, rows));
        let cursor = app.render(buffer.area, &mut buffer);
        let regions: Vec<Region> = app
            .scroll_regions()
            .iter()
            .map(|r| Region { area: r.area, key: r.key, top: r.top, animate: true })
            .collect();
        let slides = smooth.update(&regions, &buffer, elapsed);
        let pixels = gpu.render_offscreen(&mut renderer, &Frame { buffer: &buffer, cursor, target, slides: &slides });
        (pixels, regions, slides.len())
    };
    let (_, regions, _) = frame(&mut app, &mut smooth, Duration::ZERO);
    assert_eq!(regions.len(), 2, "both panels slide");
    let list = regions[0].area;
    // Down until the list scrolls.
    while app.scroll_regions()[0].top == 0 {
        app.handle_key(Key::plain(KeyCode::Down));
        let _ = frame(&mut app, &mut smooth, Duration::from_secs(1));
    }
    for _ in 0..2 {
        app.handle_key(Key::plain(KeyCode::Down));
    }
    let (sliding, _, count) = frame(&mut app, &mut smooth, Duration::from_millis(30));
    assert_eq!(count, 1, "the active list slides");
    if let Some(path) = std::env::var_os("NEARMC_SHOT_SLIDE") {
        save_png(Path::new(&path), target.0, target.1, &sliding);
    }
    let (settled, _, count) = frame(&mut app, &mut smooth, Duration::from_secs(1));
    assert_eq!(count, 0);
    // The list differs half way, the header row above it does not.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let row_bytes = |pixels: &[u8], row: u16| {
        let (y0, y1) = ((f32::from(row) * m.height) as usize, (f32::from(row + 1) * m.height) as usize);
        let width = target.0 as usize * 4;
        pixels[y0 * width..y1 * width].to_vec()
    };
    assert_eq!(row_bytes(&sliding, list.y - 1), row_bytes(&settled, list.y - 1), "the header stays");
    assert_ne!(row_bytes(&sliding, list.y + 2), row_bytes(&settled, list.y + 2), "the rows are on their way");
}
