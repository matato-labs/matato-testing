use super::{CATALOG, directory, invalid, pinned};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Seek},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};
use tar::{Builder, EntryType, Header};

fn input_name(path: &Path) -> io::Result<PathBuf> {
    let mut name = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(part) => {
                if part == ".git" || part == ".env" || part.as_bytes().starts_with(b".env.") {
                    return Err(invalid("cannot stage private input"));
                }
                name.push(part);
            }
            _ => return Err(invalid("expected a project-relative input")),
        }
    }
    if name.as_os_str().is_empty() || name.starts_with(".matato-testing/results") {
        return Err(invalid("cannot stage project root or stale results"));
    }
    Ok(name)
}

// O_PATH lets us inspect the exact inode without opening a device or blocking on a FIFO.
fn pin(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
}

fn source(root: &File, name: &Path) -> io::Result<File> {
    let mut parent = root.try_clone()?;
    for part in name.parent().expect("validated relative path").iter() {
        parent = directory(&pinned(&parent).join(part))?;
    }
    pin(&pinned(&parent).join(name.file_name().expect("validated relative path")))
}

fn paths(root: &File) -> io::Result<Vec<PathBuf>> {
    let catalog = directory(&pinned(root).join(CATALOG))?;
    let mut paths = vec![Path::new(CATALOG).join("local.sh")];
    for name in ["suites", "scenarios"] {
        match fs::symlink_metadata(pinned(&catalog).join(name)) {
            Ok(_) => paths.push(Path::new(CATALOG).join(name)),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    let manifest = match pin(&pinned(&catalog).join("local.files")) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(paths),
        Err(e) => return Err(e),
    };
    if !manifest.metadata()?.is_file() {
        return Err(invalid("local.files must be a regular file, not a symlink"));
    }
    let contents = fs::read_to_string(pinned(&manifest))?;
    paths.extend(
        contents
            .lines()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
    );
    Ok(paths)
}

pub(super) fn build(root: &Path) -> io::Result<File> {
    let root = directory(root)?;
    let mut pending = paths(&root)?;
    let mut archive = Builder::new(tempfile::tempfile()?);
    let mut seen = HashSet::new();
    while let Some(path) = pending.pop() {
        if matato_testing::runtime::is_cancelled() {
            return Err(io::Error::new(ErrorKind::Interrupted, "staging cancelled"));
        }
        let name = input_name(&path)?;
        if !seen.insert(name.clone()) {
            continue;
        }
        let file = source(&root, &name)?;
        append(&mut archive, file, &name, &mut pending)?;
    }
    let mut bundle = archive.into_inner()?;
    bundle.rewind()?;
    Ok(bundle)
}

fn append(
    archive: &mut Builder<File>,
    source: File,
    name: &Path,
    pending: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let mut header = Header::new_gnu();
    let meta = source.metadata()?;
    header.set_mtime(meta.mtime().max(0) as u64);
    header.set_uid(0);
    header.set_gid(0);
    if meta.is_file() {
        header.set_entry_type(EntryType::Regular);
        header.set_size(meta.len());
        header.set_mode(0o600 | (meta.mode() & 0o100));
        let mut reader = File::open(pinned(&source))?.take(meta.len());
        archive.append_data(&mut header, name, &mut reader)?;
        if reader.limit() != 0 {
            return Err(invalid("input changed while staging"));
        }
    } else if meta.is_dir() && name != Path::new(".matato-testing/local.sh") {
        header.set_entry_type(EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o700);
        archive.append_data(&mut header, name, io::empty())?;
        for entry in fs::read_dir(pinned(&source))? {
            pending.push(name.join(entry?.file_name()));
        }
    } else {
        return Err(invalid(
            "expected a regular input file or directory, not a link or special file",
        ));
    }
    Ok(())
}
