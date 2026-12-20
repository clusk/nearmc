//! Panel work on a directory of 100,000 entries: sorting, filtering,
//! selecting and quick search.
//!
//! `cargo bench -p nearmc-core`

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use nearmc_core::sort::sort_entries;
use nearmc_core::{Entry, EntryKind, MaskSet, Panel, SortKey, SortMode};

const COUNT: usize = 100_000;

/// A listing like a big build or photo folder: numbered names, mixed
/// extensions, some folders.
fn listing() -> Vec<Entry> {
    const EXTENSIONS: [&str; 6] = ["rs", "o", "jpg", "txt", "tar.gz", ""];
    (0..COUNT)
        .map(|i| {
            let (name, kind) = if i % 50 == 0 {
                (format!("Folder {i}"), EntryKind::Dir)
            } else {
                let ext = EXTENSIONS[i % EXTENSIONS.len()];
                let name = if ext.is_empty() {
                    format!("file_{}", i * 7919 % COUNT)
                } else {
                    format!("file_{}.{ext}", i * 7919 % COUNT)
                };
                (name, EntryKind::File)
            };
            let mut entry = Entry::new(name, kind);
            entry.size = (i as u64).wrapping_mul(2_654_435_761) % 10_000_000;
            entry.modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs((i as u64 * 7_919) % 1_000_000_000));
            entry
        })
        .collect()
}

fn sorting(c: &mut Criterion) {
    let entries = listing();
    let mut group = c.benchmark_group("sort 100k");
    for key in [SortKey::Name, SortKey::Extension, SortKey::Modified, SortKey::Size] {
        group.bench_function(key.label(), |b| {
            b.iter_batched_ref(
                || entries.clone(),
                |entries| sort_entries(entries, SortMode { key, reverse: false }),
                BatchSize::LargeInput,
            );
        });
    }
    group.finish();
}

fn panel(c: &mut Criterion) {
    let entries = listing();
    let path = PathBuf::from("/big");
    c.bench_function("panel: install 100k listing", |b| {
        b.iter_batched(
            || (Panel::new(path.clone()), entries.clone()),
            |(mut panel, entries)| {
                panel.set_listing(path.clone(), entries, None);
                panel
            },
            BatchSize::LargeInput,
        );
    });

    let mut panel = Panel::new(path.clone());
    panel.set_listing(path.clone(), entries, None);
    c.bench_function("panel: filter *.rs,*.txt|file_1*", |b| {
        b.iter(|| {
            panel.set_filter("*.rs,*.txt|file_1*");
            panel.set_filter("");
        });
    });
    c.bench_function("panel: select and deselect *.jpg", |b| {
        b.iter(|| {
            panel.select_mask("*.jpg", true, false);
            panel.select_mask("*.jpg", false, false)
        });
    });
    c.bench_function("panel: quick search, no match", |b| b.iter(|| panel.find_prefix("zz*q", 0, true)));

    let masks = MaskSet::new("*.rs,*.toml;*.tar.gz|build*");
    let names: Vec<&str> = panel.entries().iter().map(|e| e.display.as_str()).collect();
    c.bench_function("masks: 100k names", |b| b.iter(|| names.iter().filter(|n| masks.matches(n)).count()));
}

criterion_group!(benches, sorting, panel);
criterion_main!(benches);
