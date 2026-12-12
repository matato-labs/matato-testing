use super::*;
use std::{collections::BTreeMap, os::unix::fs::symlink};
use tar::{Builder, Header};
use tempfile::tempdir;

const LATEST: &[u8] = br#"{"status":"blocked","runner_error":"fixture failed"}"#;
const RUN: &str = "runs/00000000000000000000000000000001";
const REPORT: &str = "runs/00000000000000000000000000000001/report.md";
const IMAGE: &str = "runs/00000000000000000000000000000001/screenshot-000002.png";
const COLLISION: &str = "runs/ffffffffffffffffffffffffffffffff/report.md";

fn bundle(entries: &[(&str, EntryType, &[u8])]) -> File {
    let mut tar = Builder::new(tempfile::tempfile().unwrap());
    for &(name, kind, bytes) in entries {
        let mut header = Header::new_gnu();
        // Set the raw name so tests also exercise paths the tar builder normally rejects.
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(kind);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        tar.append(&header, bytes).unwrap();
    }
    tar.into_inner().unwrap()
}

#[test]
fn inputs_select_only_requested_sources_and_refuse_private_or_linked_paths() {
    let root = tempdir().unwrap();
    let catalog = root.path().join(CATALOG);
    fs::create_dir_all(catalog.join("suites/view")).unwrap();
    fs::write(catalog.join("local.sh"), "deploy").unwrap();
    fs::write(catalog.join("suites/view/suite.json"), "suite").unwrap();
    fs::write(root.path().join("app"), "binary").unwrap();
    fs::write(root.path().join("notes"), "host only").unwrap();
    let manifest = catalog.join("local.files");
    fs::write(&manifest, "./app\r\n").unwrap();
    let mut tar = Archive::new(inputs(root.path()).unwrap());
    let mut files = BTreeMap::new();
    for entry in tar.entries().unwrap() {
        let mut entry = entry.unwrap();
        assert_eq!(entry.header().mode().unwrap() & 0o077, 0);
        if entry.header().entry_type().is_file() {
            let mut bytes = String::new();
            entry.read_to_string(&mut bytes).unwrap();
            files.insert(entry.path().unwrap().into_owned(), bytes);
        }
    }
    assert_eq!(
        files,
        BTreeMap::from([
            (".matato-testing/local.sh".into(), "deploy".into()),
            (
                ".matato-testing/suites/view/suite.json".into(),
                "suite".into()
            ),
            ("app".into(), "binary".into()),
        ])
    );
    fs::create_dir(catalog.join("results")).unwrap();
    fs::write(catalog.join("suites/.env.local"), "secret").unwrap();
    assert!(inputs(root.path()).is_err());
    fs::remove_file(catalog.join("suites/.env.local")).unwrap();
    symlink(&catalog, root.path().join("linked")).unwrap();
    for name in [".matato-testing/results", "linked/local.sh", "../app", "."] {
        fs::write(&manifest, name).unwrap();
        assert!(inputs(root.path()).is_err(), "{name}");
    }
    fs::remove_file(&manifest).unwrap();
    symlink(root.path().join("app"), &manifest).unwrap();
    assert!(inputs(root.path()).is_err());
}

#[test]
fn imports_private_evidence_and_recovers_the_runner_error() {
    let root = tempdir().unwrap();
    let catalog = root.path().join(CATALOG);
    fs::create_dir(&catalog).unwrap();
    let tar = bundle(&[
        ("./", EntryType::Directory, b""),
        ("./latest.json", EntryType::Regular, LATEST),
        (REPORT, EntryType::Regular, b"report"),
        (IMAGE, EntryType::Regular, b"png"),
    ]);
    assert_eq!(import(root.path(), tar).unwrap(), 3);
    let results = catalog.join("results");
    for (name, bytes) in [
        ("latest.json", LATEST),
        (REPORT, b"report"),
        (IMAGE, b"png"),
    ] {
        let path = results.join(name);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(
        fs::metadata(results.join(RUN))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
}

#[test]
fn invalid_or_conflicting_bundles_leave_previous_evidence_intact() {
    let root = tempdir().unwrap();
    let results = root.path().join(CATALOG).join("results");
    let existing = results.join(COLLISION);
    fs::create_dir_all(existing.parent().unwrap()).unwrap();
    fs::write(&existing, b"original run").unwrap();
    fs::write(results.join("latest.json"), b"original latest").unwrap();
    let oversized_png = vec![0; 2 * MIB as usize + 1];
    for extra in [
        ("../escaped", EntryType::Regular, b"unsafe".as_slice()),
        (IMAGE, EntryType::Symlink, b""),
        (IMAGE, EntryType::Regular, &oversized_png),
        (REPORT, EntryType::Regular, b"duplicate"),
        (COLLISION, EntryType::Regular, b"replacement"),
    ] {
        let tar = bundle(&[
            (REPORT, EntryType::Regular, b"new run"),
            ("latest.json", EntryType::Regular, LATEST),
            extra,
        ]);
        assert!(import(root.path(), tar).is_err());
        assert!(!results.join(RUN).exists());
        assert!(!results.join("escaped").exists());
        assert_eq!(fs::read(&existing).unwrap(), b"original run");
        assert_eq!(
            fs::read(results.join("latest.json")).unwrap(),
            b"original latest"
        );
    }
}

#[test]
fn rejects_oversized_bundle_invalid_verdict_and_linked_results_directory() {
    let root = tempdir().unwrap();
    let catalog = root.path().join(CATALOG);
    fs::create_dir(&catalog).unwrap();
    let valid = || bundle(&[("latest.json", EntryType::Regular, LATEST)]);
    let oversized = valid();
    oversized.set_len(24 * MIB + 1).unwrap();
    assert!(import(root.path(), oversized).is_err());
    let bad = bundle(&[(
        "latest.json",
        EntryType::Regular,
        br#"{"status":"ok","runner_error":true}"#,
    )]);
    assert!(import(root.path(), bad).is_err());
    assert!(!catalog.join("results/latest.json").exists());
    fs::remove_dir(catalog.join("results")).unwrap();
    let outside = tempdir().unwrap();
    symlink(outside.path(), catalog.join("results")).unwrap();
    assert!(import(root.path(), valid()).is_err());
    assert_eq!(outside.path().read_dir().unwrap().count(), 0);
}
