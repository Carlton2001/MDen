use std::{error::Error, hint::black_box, time::Instant};

use mden_core::Document;

const SECTION: &str = "## Section\n\nA paragraph with **emphasis**, `inline code`, and [a reference][link].\nIt also includes a local image ![diagram](assets/diagram.png).\n\n- [x] First task\n- [ ] Second task\n\n| Left | Right |\n| :--- | ---: |\n| Cell | 42 |\n\n```rust\nlet x = 1;\nprintln!(\"{x}\");\n```\n\n";
const SAMPLES: usize = 300;

fn main() -> Result<(), Box<dyn Error>> {
    let source = format!("# Benchmark\n\n{}[link]: /first\n", SECTION.repeat(240));
    let edit = source.len() - "/first\n".len()..source.len() - 1;
    let mut document = Document::new(&source, None);
    let mut samples = Vec::with_capacity(SAMPLES);
    for iteration in 0..SAMPLES + 25 {
        let replacement = if iteration % 2 == 0 {
            "/other"
        } else {
            "/first"
        };
        let start = Instant::now();
        document.apply_edit(edit.clone(), black_box(replacement))?;
        let elapsed = start.elapsed();
        black_box(document.ast());
        if iteration >= 25 {
            samples.push(elapsed);
        }
    }
    samples.sort_unstable();
    let median = samples[SAMPLES.div_ceil(2) - 1];
    let p95 = samples[(SAMPLES * 95).div_ceil(100) - 1];
    println!(
        "{} lines, {SAMPLES} edits, parse and reindex median {:.3} ms, p95 {:.3} ms",
        source.lines().count(),
        median.as_secs_f64() * 1_000.0,
        p95.as_secs_f64() * 1_000.0
    );
    Ok(())
}
