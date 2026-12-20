//! Reading a directory of 100,000 files from the disk.
//!
//! `cargo bench -p nearmc-vfs`

#![allow(clippy::unwrap_used, reason = "a benchmark: a failed setup should stop it")]

use std::fs;

use criterion::{Criterion, criterion_group, criterion_main};
use nearmc_vfs::{LocalFs, Vfs};

const COUNT: usize = 100_000;

fn listing(c: &mut Criterion) {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..COUNT {
        fs::File::create(dir.path().join(format!("file_{i}.txt"))).unwrap();
    }
    let mut group = c.benchmark_group("read_dir");
    group.sample_size(10);
    group.bench_function("100k files", |b| {
        b.iter(|| {
            let entries = LocalFs.read_dir(dir.path()).unwrap();
            assert_eq!(entries.len(), COUNT);
            entries
        });
    });
    group.finish();
}

criterion_group!(benches, listing);
criterion_main!(benches);
