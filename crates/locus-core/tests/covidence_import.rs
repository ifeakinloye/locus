//! Covidence CSV and RIS parsing, PDF pairing and import, through the public API.

use std::path::PathBuf;

use locus_core::{
    CovidenceRecord, LocusError, LocusStore, match_records_to_pdf_folder, parse_covidence_csv,
    parse_ris,
};

fn record(title: &str, authors_year: Option<&str>, doi: Option<&str>) -> CovidenceRecord {
    CovidenceRecord {
        title: title.into(),
        authors_year: authors_year.map(String::from),
        doi: doi.map(String::from),
        ..CovidenceRecord::default()
    }
}

#[test]
fn a_covidence_csv_export_is_read_by_column_name() {
    let csv = "\u{feff}Title,Authors,Abstract,Published Year,DOI,Covidence #,Notes,Tags,Exclusion Reason\n\
        \"Video CBT, a trial\",\"Smith, John; Doe, Jane; Roe, Al\",Long,2021,https://doi.org/10.1000/AbC,#12,\"Line one\nline two\",priority,Wrong population\n\
        Two authors,John Smith; van der Berg JA,,2020,doi: 10.1/x,#13,,,\n\
        Comma list,\"Smith J, Doe A, Roe B\",,2019\n\
        ,Nobody,,2000,,,,,\n\
        Bare title,,,,,,,,\n";
    let records = parse_covidence_csv(csv).unwrap();
    assert_eq!(
        records[0],
        CovidenceRecord {
            title: "Video CBT, a trial".into(),
            authors: Some("Smith, John; Doe, Jane; Roe, Al".into()),
            authors_year: Some("Smith et al., 2021".into()),
            journal: None,
            year: Some("2021".into()),
            doi: Some("10.1000/AbC".into()),
            covidence_id: Some("12".into()),
            abstract_text: Some("Long".into()),
            notes: Some("Line one\nline two\nTags: priority".into()),
            exclusion_reason: Some("Wrong population".into()),
            matched_pdf: None,
        }
    );
    let rest: Vec<_> = records[1..]
        .iter()
        .map(|r| (r.title.as_str(), r.authors_year.as_deref(), r.doi.as_deref()))
        .collect();
    assert_eq!(
        rest,
        [
            (
                "Two authors",
                Some("Smith & van der Berg, 2020"),
                Some("10.1/x")
            ),
            ("Comma list", Some("Smith et al., 2019"), None),
            ("Bare title", None, None),
        ]
    );

    let study = parse_covidence_csv("study,title,year\nOkafor 2025,A,1999\n").unwrap();
    assert_eq!(study[0].authors_year.as_deref(), Some("Okafor 2025"));

    // Rayyan CSV column aliases.
    let rayyan = "key,title,authors,year,journal,url,abstract,notes,doi\n\
        rayyan-42,Mindfulness RCT,\"Patel, Dev; Lee, Anna\",2023,Lancet Psychiatry,https://example.com,Trial abstract.,Good fit,10.1016/j.lanpsy.2023.1\n";
    let rayyan_records = parse_covidence_csv(rayyan).unwrap();
    assert_eq!(rayyan_records.len(), 1);
    assert_eq!(rayyan_records[0].covidence_id.as_deref(), Some("rayyan-42"));
    assert_eq!(
        rayyan_records[0].authors.as_deref(),
        Some("Patel, Dev; Lee, Anna")
    );
    assert_eq!(rayyan_records[0].journal.as_deref(), Some("Lancet Psychiatry"));
    assert_eq!(rayyan_records[0].year.as_deref(), Some("2023"));
    assert_eq!(rayyan_records[0].abstract_text.as_deref(), Some("Trial abstract."));
    assert_eq!(rayyan_records[0].notes.as_deref(), Some("Good fit"));
    assert_eq!(rayyan_records[0].doi.as_deref(), Some("10.1016/j.lanpsy.2023.1"));

    assert!(matches!(
        parse_covidence_csv("Name,Year\nx,2000\n"),
        Err(LocusError::Invalid(_))
    ));
}

#[test]
fn ris_records_are_read_with_wrapped_lines_and_a_missing_end() {
    let ris = "\u{feff}TY  - JOUR\r\n\
        TI  - A trial of video therapy for\r\n\
        anxious adolescents\r\n\
        AU  - Smith, John\r\n\
        AU  - Doe, Jane\r\n\
        PY  - 2021/03/02\r\n\
        DO  - 10.1000/abc\r\n\
        AB  - An abstract.\r\n\
        N1  - First note\r\n\
        N1  - Second note\r\n\
        ER  - \r\n\
        \r\n\
        TY  - JOUR\r\n\
        AU  - Nobody\r\n\
        ER  -\r\n\
        TY  - JOUR\r\n\
        T1  - Unterminated record\r\n\
        A1  - Lee K\r\n\
        Y1  - 2019\r\n\
        AB  - Only an abstract.\r\n";
    let records = parse_ris(ris);
    assert_eq!(
        records,
        [
            CovidenceRecord {
                title: "A trial of video therapy for anxious adolescents".into(),
                authors: Some("Smith, John; Doe, Jane".into()),
                authors_year: Some("Smith & Doe, 2021".into()),
                journal: None,
                year: Some("2021".into()),
                doi: Some("10.1000/abc".into()),
                abstract_text: Some("An abstract.".into()),
                notes: Some("First note\nSecond note".into()),
                ..CovidenceRecord::default()
            },
            CovidenceRecord {
                title: "Unterminated record".into(),
                authors: Some("Lee K".into()),
                authors_year: Some("Lee, 2019".into()),
                year: Some("2019".into()),
                abstract_text: Some("Only an abstract.".into()),
                notes: None,
                ..CovidenceRecord::default()
            },
        ]
    );
    assert!(parse_ris("not a ris file").is_empty());

    // RIS journal tag aliases: JF, T2, JA.
    let ris_journals = "TY  - JOUR\nTI  - J1\nJF  - Full Journal\nER  -\n\
                        TY  - JOUR\nTI  - J2\nT2  - Secondary Journal\nER  -\n\
                        TY  - JOUR\nTI  - J3\nJA  - Abbrev J\nER  -\n";
    let parsed_j = parse_ris(ris_journals);
    let journals: Vec<_> = parsed_j.iter().map(|r| r.journal.as_deref()).collect();
    assert_eq!(
        journals,
        [Some("Full Journal"), Some("Secondary Journal"), Some("Abbrev J")]
    );
}

#[test]
fn pdfs_are_paired_by_doi_title_and_author_but_never_on_a_guess() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "10.1000_abc12.pdf",
        "Sleep therapy in school children.PDF",
        "Digital cognitive behavioral therapy for gene.pdf",
        "okafor2025.pdf",
        "Lee 2019.pdf",
        "notes.txt",
    ] {
        std::fs::write(dir.path().join(name), "x").unwrap();
    }
    let mut records = vec![
        record("Unrelated words", None, Some("10.1000/abc1")),
        record("Matched by identifier", None, Some("10.1000/ABC12")),
        record("Sleep therapy in school children", None, None),
        record(
            "Digital cognitive behavioral therapy for generalized anxiety",
            None,
            None,
        ),
        record("Fourth study", Some("Okafor et al., 2025"), None),
        record("First Lee study", Some("Lee, 2019"), None),
        record("Second Lee study", Some("Lee et al., 2019"), None),
        record("Wrong year", Some("Okafor, 2024"), None),
    ];
    assert_eq!(match_records_to_pdf_folder(&mut records, dir.path()).unwrap(), 4);
    let names: Vec<_> = records
        .iter()
        .map(|r| {
            r.matched_pdf
                .as_ref()
                .map(|p| p.file_name().unwrap().to_str().unwrap())
        })
        .collect();
    assert_eq!(
        names,
        [
            None,
            Some("10.1000_abc12.pdf"),
            Some("Sleep therapy in school children.PDF"),
            Some("Digital cognitive behavioral therapy for gene.pdf"),
            Some("okafor2025.pdf"),
            None,
            None,
            None,
        ]
    );
    assert_eq!(match_records_to_pdf_folder(&mut records, dir.path()).unwrap(), 0);
    assert!(match_records_to_pdf_folder(&mut records, &dir.path().join("no")).is_err());

    // Tier 0: Covidence ID matching (#1234, 1234_, 1234-, study_1234).
    let cov_dir = tempfile::tempdir().unwrap();
    for name in [
        "1234_smith.pdf",
        "5678-jones.pdf",
        "study_9012.pdf",
        "review #3456 final.pdf",
        "12345_other.pdf",
    ] {
        std::fs::write(cov_dir.path().join(name), "x").unwrap();
    }
    let mut cov_records = vec![
        CovidenceRecord {
            covidence_id: Some("1234".into()),
            ..record("A", None, None)
        },
        CovidenceRecord {
            covidence_id: Some("5678".into()),
            ..record("B", None, None)
        },
        CovidenceRecord {
            covidence_id: Some("9012".into()),
            ..record("C", None, None)
        },
        CovidenceRecord {
            covidence_id: Some("3456".into()),
            ..record("D", None, None)
        },
    ];
    assert_eq!(
        match_records_to_pdf_folder(&mut cov_records, cov_dir.path()).unwrap(),
        4
    );
    let cov_names: Vec<_> = cov_records
        .iter()
        .map(|r| r.matched_pdf.as_ref().unwrap().file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        cov_names,
        [
            "1234_smith.pdf",
            "5678-jones.pdf",
            "study_9012.pdf",
            "review #3456 final.pdf",
        ]
    );

    // Reusable single-PDF matcher against unlinked Paper rows.
    let store = LocusStore::open_in_memory().unwrap();
    let project = store.create_project("Cov", "").unwrap();
    let recs = parse_covidence_csv(
        "Title,Covidence #,DOI\nFirst study,#1234,10.1000/one\nSecond study,#9999,10.1000/two\n",
    )
    .unwrap();
    store.import_covidence_records(&project.id, &recs).unwrap();
    let unlinked = store.list_papers(&project.id).unwrap();
    assert_eq!(
        locus_core::match_pdf_to_unlinked_papers(&cov_dir.path().join("1234_smith.pdf"), &unlinked),
        Some(unlinked[0].id.clone())
    );
    assert_eq!(
        locus_core::match_pdf_to_unlinked_papers(&cov_dir.path().join("12345_other.pdf"), &unlinked),
        None
    );
}

#[test]
fn importing_twice_adds_nothing_and_attaches_pdfs_found_later() {
    let store = LocusStore::open_in_memory().unwrap();
    let project = store.create_project("P", "").unwrap();
    store
        .add_paper(&project.id, "Already Here!", "/pdfs/here.pdf", 3)
        .unwrap();
    store
        .add_paper(&project.id, "scan 004", "/pdfs/scan_004.pdf", 3)
        .unwrap();

    let mut records = vec![
        record("already here", Some("Smith, 2021"), None),
        CovidenceRecord {
            matched_pdf: Some(PathBuf::from("/pdfs/scan_004.pdf")),
            ..record("A different title for the same file", None, None)
        },
        CovidenceRecord {
            notes: Some("Check table 2".into()),
            exclusion_reason: Some("Wrong design".into()),
            ..record("Needs a PDF", Some("Lee, 2019"), None)
        },
        CovidenceRecord {
            matched_pdf: Some(PathBuf::from("/pdfs/with.pdf")),
            ..record("Has a PDF", None, None)
        },
        record("Needs a PDF", Some("Lee, 2019"), None),
        record("Editorial", Some("Adams, 2001"), None),
        record("Editorial", Some("Baker, 2002"), None),
        record("   ", None, None),
    ];
    let first = store
        .import_covidence_records(&project.id, &records)
        .unwrap();
    assert_eq!(first.added_paper_ids.len(), 4);
    assert_eq!(first.added_without_pdf, 3);
    assert_eq!(first.skipped_duplicates, 3);
    assert_eq!(first.linked_pdfs, 0);

    let papers = store.list_papers(&project.id).unwrap();
    let added = &papers[2];
    assert_eq!(added.title, "Needs a PDF");
    assert_eq!(added.full_title.as_deref(), Some("Needs a PDF"));
    assert_eq!(added.authors_year.as_deref(), Some("Lee, 2019"));
    assert_eq!(added.file_path, "");
    assert_eq!(
        added.user_note.as_deref(),
        Some("Check table 2\nCovidence exclusion reason: Wrong design")
    );
    assert_eq!(added.user_decision, None);
    assert_eq!(papers[3].file_path, "/pdfs/with.pdf");

    records[2].matched_pdf = Some(PathBuf::from("/pdfs/lee.pdf"));
    let second = store
        .import_covidence_records(&project.id, &records[..7])
        .unwrap();
    assert!(second.added_paper_ids.is_empty());
    assert_eq!(second.linked_pdfs, 1);
    assert_eq!(second.skipped_duplicates, 6);
    let papers = store.list_papers(&project.id).unwrap();
    assert_eq!(papers.len(), 6);
    assert_eq!(papers[2].file_path, "/pdfs/lee.pdf");

    assert!(matches!(
        store.import_covidence_records("missing", &records),
        Err(LocusError::NotFound { .. })
    ));
}
