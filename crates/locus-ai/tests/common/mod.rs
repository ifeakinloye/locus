//! A real one-page PDF and its criteria, shared by the loopback and live tests.

use std::sync::Arc;

use locus_ai::ScreeningRequest;
use locus_core::{Criterion, CriterionKind};
use locus_pdf::PdfDocument;

pub const LINES: &[&str] = &[
    "Table 1 Baseline characteristics",
    "We enrolled 118 adolescents aged 12 to 17 years.",
    "Participants were randomized to video therapy or a waitlist.",
    "The effect was significant at eight weeks.",
];

pub fn pdf_bytes(lines: &[&str]) -> Vec<u8> {
    let mut content = String::from("BT /F1 12 Tf 72 720 Td 18 TL\n");
    for line in lines {
        content.push_str(&format!("({line}) Tj T*\n"));
    }
    content.push_str("ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF",
            objects.len() + 1
        )
        .bytes(),
    );
    out
}

fn criterion(id: &str, position: i32, title: &str, description: &str) -> Criterion {
    Criterion {
        id: id.into(),
        project_id: "proj".into(),
        position,
        title: title.into(),
        description: description.into(),
        kind: CriterionKind::Inclusion,
        options: vec![],
        approved: true,
    }
}

pub fn request() -> ScreeningRequest {
    let pdf = PdfDocument::from_bytes(Arc::new(pdf_bytes(LINES))).expect("valid test PDF");
    let mut draft = criterion(
        "c-draft",
        0,
        "Unapproved",
        "Not yet accepted by the reviewer",
    );
    draft.approved = false;
    ScreeningRequest {
        doc: Arc::new(pdf.extract_document()),
        pdf: Some(pdf),
        criteria: vec![
            criterion("c-design", 2, "Randomized", "Participants are randomized."),
            criterion(
                "c-age",
                1,
                "Adolescents",
                "Ages 12 to 17, as shown in a table.",
            ),
            draft,
        ],
        send_table_figure_images: true,
    }
}
