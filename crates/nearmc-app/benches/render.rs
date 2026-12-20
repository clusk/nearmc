//! Drawing one whole frame: two panels over a directory of 10,000 files,
//! the command line and the key bar, as every key press does.
//!
//! `cargo bench -p nearmc-app`

#![allow(clippy::unwrap_used, reason = "a benchmark: a failed setup should stop it")]

use std::fs;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use nearmc_app::{App, Buffer, Options, Rect};

fn frame(c: &mut Criterion) {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..10_000 {
        fs::write(dir.path().join(format!("file_{i}.txt")), b"x").unwrap();
    }
    let options =
        Options { left: dir.path().to_path_buf(), right: dir.path().to_path_buf(), config_path: None, waker: None };
    let mut app = App::new(options);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.busy() && Instant::now() < deadline {
        app.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    app.poll();

    for (name, width, height) in [("frame 120x40", 120, 40), ("frame 300x90", 300, 90)] {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        c.bench_function(name, |b| {
            b.iter(|| {
                buf.reset();
                app.render(area, &mut buf)
            });
        });
    }
}

criterion_group!(benches, frame);
criterion_main!(benches);
