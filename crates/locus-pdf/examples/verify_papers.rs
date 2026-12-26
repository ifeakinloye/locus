//! Groundwork verification harness for `locus-pdf`.
//!
//! Usage:
//!   cargo run -p locus-pdf --example verify_papers -- /tmp/locus-test-papers /tmp/locus-pdf-verify

use std::path::PathBuf;
use std::time::Instant;

use locus_pdf::{HighlightOverlay, PdfDocument};

fn pick_test_quote(chunk_text: &str) -> Option<String> {
    // Keep ALL raw lines in original order so adjacent pairs are genuinely contiguous!
    let raw_lines: Vec<&str> = chunk_text.lines().map(str::trim).collect();

    // First look for a genuinely adjacent hyphenated line wrap.
    for pair in raw_lines.windows(2) {
        if pair[0].len() >= 25 && pair[0].ends_with('-') && !pair[1].is_empty() {
            let w1: Vec<&str> = pair[0].split_whitespace().collect();
            let w2: Vec<&str> = pair[1].split_whitespace().collect();
            if w1.len() >= 3 && w2.len() >= 2 {
                let left = w1[w1.len() - 3..].join(" ");
                let right = w2[..w2.len().min(3)].join(" ");
                let joined = format!("{}{}", left.trim_end_matches('-'), right);
                if joined.split_whitespace().count() >= 4 {
                    return Some(joined);
                }
            }
        }
    }

    // Otherwise pick two genuinely adjacent body lines from the middle of the chunk.
    let mid_start = raw_lines.len() / 3;
    for pair in raw_lines[mid_start..].windows(2) {
        if pair[0].len() >= 30 && pair[1].len() >= 30 {
            let w1: Vec<&str> = pair[0].split_whitespace().collect();
            let w2: Vec<&str> = pair[1].split_whitespace().collect();
            if w1.len() >= 4 && w2.len() >= 4 {
                return Some(format!(
                    "{} {}",
                    w1[w1.len() - 4..].join(" "),
                    w2[..4].join(" ")
                ));
            }
        }
    }

    // Fallback: any 6-word run from the chunk.
    let words: Vec<&str> = chunk_text.split_whitespace().collect();
    if words.len() >= 8 {
        return Some(words[2..8].join(" "));
    }
    None
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let input_dir = PathBuf::from(
        args.get(1)
            .map(String::as_str)
            .unwrap_or("/tmp/locus-test-papers"),
    );
    let output_dir = PathBuf::from(
        args.get(2)
            .map(String::as_str)
            .unwrap_or("/tmp/locus-pdf-verify"),
    );
    std::fs::create_dir_all(&output_dir)?;

    let mut pdfs: Vec<PathBuf> = std::fs::read_dir(&input_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")))
        .collect();
    pdfs.sort();

    println!(
        "{:<34} {:>5} {:>7} {:>8} {:>8} {:>5} {}",
        "PAPER", "PAGES", "PARSEms", "TEXTms", "RENDms", "BOXES", "STATUS / QUOTE"
    );
    println!("{}", "-".repeat(115));

    let mut passed = 0usize;
    let mut failed = 0usize;

    for pdf_path in &pdfs {
        let name = pdf_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");

        let t0 = Instant::now();
        let doc = match PdfDocument::open(pdf_path) {
            Ok(d) => d,
            Err(e) => {
                println!("{name:<34} FAIL parse: {e}");
                failed += 1;
                continue;
            }
        };
        let parse_ms = t0.elapsed().as_millis();

        let t1 = Instant::now();
        let extracted = doc.extract_document();
        let text_ms = t1.elapsed().as_millis();

        let Some(chunk) = extracted
            .chunks
            .iter()
            .find(|c| c.text.len() > 250)
            .or_else(|| extracted.chunks.first())
        else {
            println!(
                "{name:<34} {:>5} {:>7} {:>8} {:>8} {:>5} FAIL no text extracted",
                doc.page_count(),
                parse_ms,
                text_ms,
                0,
                0
            );
            failed += 1;
            continue;
        };

        let Some(quote) = pick_test_quote(&chunk.text) else {
            println!("{name:<34} FAIL could not pick quote from {}", chunk.id);
            failed += 1;
            continue;
        };

        let verified = match extracted.verify_quote(&chunk.id, &quote) {
            Ok(v) => v,
            Err(e) => {
                println!("{name:<34} FAIL verify_quote: {e} (quote={quote:?})");
                failed += 1;
                continue;
            }
        };

        let overlays: Vec<HighlightOverlay> = verified
            .rects
            .iter()
            .copied()
            .map(HighlightOverlay::amber)
            .collect();

        let page_idx = (verified.page as usize).saturating_sub(1);
        let t2 = Instant::now();
        let bmp = match doc.render_page_with_highlights(page_idx, 1.5, &overlays) {
            Ok(b) => b,
            Err(e) => {
                println!("{name:<34} FAIL render: {e}");
                failed += 1;
                continue;
            }
        };
        let rend_ms = t2.elapsed().as_millis();

        let stem = pdf_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("paper");
        let out_png = output_dir.join(format!("{stem}_p{}.png", verified.page));
        bmp.save_png(&out_png)?;

        let preview: String = verified.quote.chars().take(48).collect();
        println!(
            "{name:<34} {:>5} {:>7} {:>8} {:>8} {:>5} OK [{}] \"{}\"",
            doc.page_count(),
            parse_ms,
            text_ms,
            rend_ms,
            verified.rects.len(),
            verified.chunk_id,
            preview
        );
        passed += 1;
    }

    println!("{}", "-".repeat(115));
    println!(
        "Summary: {passed}/{} papers verified and rendered to {}",
        pdfs.len(),
        output_dir.display()
    );
    if failed > 0 {
        std::process::exit(1);
    }
    Ok(())
}
