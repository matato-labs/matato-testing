use super::archive::{import, inputs};
use crate::scenarios::World;
use cucumber::{given, then, when};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::{PermissionsExt, symlink},
};
use tar::{Archive, Builder, EntryType, Header};
use tempfile::{TempDir, tempdir};

const CATALOG: &str = ".matato-testing";
const MIB: u64 = 1024 * 1024;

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

#[given("a project with a deployment script, a suite and one requested binary")]
fn project(world: &mut World) {
    let root = tempdir().unwrap();
    let catalog = root.path().join(CATALOG);
    fs::create_dir_all(catalog.join("suites/view")).unwrap();
    fs::write(catalog.join("local.sh"), "deploy").unwrap();
    fs::write(catalog.join("suites/view/suite.json"), "suite").unwrap();
    fs::write(root.path().join("app"), "binary").unwrap();
    fs::write(root.path().join("notes"), "host only").unwrap();
    let manifest = catalog.join("local.files");
    fs::write(manifest, "./app\r\n").unwrap();
    world.put(root);
}

#[given(expr = "the upload includes {string}")]
fn unsafe_input(world: &mut World, name: String) {
    let root = world.get::<TempDir>().path();
    let catalog = root.join(CATALOG);
    fs::create_dir(catalog.join("results")).unwrap();
    let manifest = catalog.join("local.files");
    match name.as_str() {
        "a private suite file" => fs::write(catalog.join("suites/.env.local"), "secret").unwrap(),
        "a linked manifest" => {
            fs::remove_file(&manifest).unwrap();
            symlink(root.join("app"), manifest).unwrap();
        }
        _ => {
            symlink(&catalog, root.join("linked")).unwrap();
            fs::write(manifest, name).unwrap();
        }
    }
}

#[when("I package the project")]
fn package(world: &mut World) {
    world.put(inputs(world.get::<TempDir>().path()));
}

#[then("only the deployment script, suite and binary are packaged privately")]
fn contents(world: &mut World) {
    let mut tar = Archive::new(world.get::<io::Result<File>>().as_ref().unwrap());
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
}

#[then("packaging fails")]
fn rejected(world: &mut World) {
    assert!(world.get::<io::Result<File>>().is_err());
}

#[given("an empty evidence catalog")]
fn catalog(world: &mut World) {
    let root = tempdir().unwrap();
    fs::create_dir(root.path().join(CATALOG)).unwrap();
    world.put(root);
}

#[when("I import a blocked verdict with a runner error, report and screenshot")]
fn blocked(world: &mut World) {
    let tar = bundle(&[
        ("./", EntryType::Directory, b""),
        ("./latest.json", EntryType::Regular, LATEST),
        (REPORT, EntryType::Regular, b"report"),
        (IMAGE, EntryType::Regular, b"png"),
    ]);

    world.put(import(world.get::<TempDir>().path(), tar));
}

#[then("the runner returns code 3 and stores the original files privately")]
fn private(world: &mut World) {
    assert_eq!(*world.get::<io::Result<u8>>().as_ref().unwrap(), 3);
    let catalog = world.get::<TempDir>().path().join(CATALOG);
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

#[given("a previous run and latest verdict")]
fn previous(world: &mut World) {
    let root = tempdir().unwrap();
    let results = root.path().join(CATALOG).join("results");
    let existing = results.join(COLLISION);
    fs::create_dir_all(existing.parent().unwrap()).unwrap();
    fs::write(&existing, b"original run").unwrap();
    fs::write(results.join("latest.json"), b"original latest").unwrap();

    world.put(root);
}

#[when(expr = "I import a new run with {string}")]
fn conflict(world: &mut World, problem: String) {
    let oversized_png;
    let extra: (&str, EntryType, &[u8]) = match problem.as_str() {
        "a parent path" => ("../escaped", EntryType::Regular, b"unsafe".as_slice()),
        "a linked screenshot" => (IMAGE, EntryType::Symlink, b""),
        "a screenshot over 2 MiB" => {
            oversized_png = vec![0; 2 * MIB as usize + 1];
            (IMAGE, EntryType::Regular, oversized_png.as_slice())
        }
        "a duplicate report" => (REPORT, EntryType::Regular, b"duplicate"),
        "an existing report" => (COLLISION, EntryType::Regular, b"replacement"),
        _ => panic!("unknown conflict: {problem}"),
    };
    let tar = bundle(&[
        (REPORT, EntryType::Regular, b"new run"),
        ("latest.json", EntryType::Regular, LATEST),
        extra,
    ]);
    world.put(import(world.get::<TempDir>().path(), tar));
}

#[then("the import fails")]
fn failed(world: &mut World) {
    assert!(world.get::<io::Result<u8>>().is_err());
}

#[then("no entry escapes and the previous evidence is unchanged")]
fn unchanged(world: &mut World) {
    let results = world.get::<TempDir>().path().join(CATALOG).join("results");
    let existing = results.join(COLLISION);
    assert!(!results.join(RUN).exists());
    assert!(!results.join("escaped").exists());
    assert_eq!(fs::read(&existing).unwrap(), b"original run");
    assert_eq!(
        fs::read(results.join("latest.json")).unwrap(),
        b"original latest"
    );
}

struct Outside(TempDir);

#[when(expr = "I import evidence with {string}")]
fn invalid(world: &mut World, problem: String) {
    let valid = || bundle(&[("latest.json", EntryType::Regular, LATEST)]);
    let tar = match problem.as_str() {
        "a bundle over 24 MiB" => {
            let file = valid();
            file.set_len(24 * MIB + 1).unwrap();
            file
        }
        "an invalid verdict" => bundle(&[(
            "latest.json",
            EntryType::Regular,
            br#"{"status":"ok","runner_error":true}"#,
        )]),
        "a linked results directory" => {
            let outside = tempdir().unwrap();
            symlink(
                outside.path(),
                world.get::<TempDir>().path().join(CATALOG).join("results"),
            )
            .unwrap();
            world.put(Outside(outside));
            valid()
        }
        _ => panic!("unknown problem: {problem}"),
    };
    world.put(import(world.get::<TempDir>().path(), tar));
}

#[then("no latest verdict is published")]
fn unpublished(world: &mut World) {
    assert!(
        !world
            .get::<TempDir>()
            .path()
            .join(CATALOG)
            .join("results/latest.json")
            .exists()
    );
}

#[then("the results directory is empty")]
fn unstaged(world: &mut World) {
    let results = world.get::<TempDir>().path().join(CATALOG).join("results");
    assert_eq!(fs::read_dir(results).unwrap().count(), 0);
}

#[then("the linked directory stays empty")]
fn empty(world: &mut World) {
    assert_eq!(
        world.get::<Outside>().0.path().read_dir().unwrap().count(),
        0
    );
}
