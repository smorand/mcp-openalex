//! Criterion benchmark for cache-key / URL normalization.

use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use openalex_core::{Config, OpenAlexClient};

fn bench_build_url(c: &mut Criterion) {
    let client = OpenAlexClient::new(Arc::new(Config::default())).expect("client");
    let params = vec![
        ("search".to_string(), "climate change".to_string()),
        ("filter".to_string(), "publication_year:2023".to_string()),
        ("sort".to_string(), "cited_by_count:desc".to_string()),
        ("per-page".to_string(), "25".to_string()),
    ];
    c.bench_function("build_url_normalized", |b| {
        b.iter(|| {
            let url = client.build_url("works", std::hint::black_box(&params));
            std::hint::black_box(url);
        });
    });
}

criterion_group!(benches, bench_build_url);
criterion_main!(benches);
