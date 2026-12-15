use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

use rustix::{
    fs::{self, AtFlags, Dir, Mode, OFlags, RenameFlags},
    io::Errno,
};
use uuid::Uuid;
use vibemux_workflow::Sha256Digest;

use super::{AdmittedProposal, ApplyError, RunWorkspace, TargetSnapshot, WritableGrant};

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

fn directory(path: &str) -> Result<File, ApplyError> {
    let mut parts = Path::new(path).components();
    if parts.next() != Some(Component::RootDir) {
        return Err(ApplyError::Owner);
    }
    let mut current =
        File::from(fs::open("/", DIRECTORY, Mode::empty()).map_err(|_| ApplyError::Io)?);
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(ApplyError::Owner);
        };
        current = File::from(
            fs::openat(&current, name, DIRECTORY, Mode::empty()).map_err(|_| ApplyError::Owner)?,
        );
    }
    Ok(current)
}

fn identity(file: &File) -> Result<(u64, u64), ApplyError> {
    let meta = file.metadata().map_err(|_| ApplyError::Io)?;
    Ok((meta.dev(), meta.ino()))
}

/// An exact spelling is required even when this volume resolves case or
/// Unicode aliases. No-follow lookup also keeps dangling symlinks visible.
fn present(parent: &File, name: &str) -> Result<bool, ApplyError> {
    match fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => {
            let mut entries = Dir::read_from(parent).map_err(|_| ApplyError::Io)?;
            for (index, item) in (&mut entries).enumerate() {
                if index >= 65_536 {
                    return Err(ApplyError::Limit);
                }
                if item.map_err(|_| ApplyError::Io)?.file_name().to_bytes() == name.as_bytes() {
                    return Ok(true);
                }
            }
            Err(ApplyError::Target)
        }
        Err(Errno::NOENT) => Ok(false),
        Err(_) => Err(ApplyError::Target),
    }
}

fn parent_of<'a>(
    root: &File,
    path: &'a str,
    create: bool,
    changed: &mut bool,
    fence: &impl Fn() -> bool,
) -> Result<(Option<File>, &'a str), ApplyError> {
    let mut handle = root.try_clone().map_err(|_| ApplyError::Io)?;
    let mut parts = path.split('/').peekable();
    while let Some(name) = parts.next() {
        if parts.peek().is_none() {
            return Ok((Some(handle), name));
        }
        if !present(&handle, name)? {
            if !create {
                return Ok((None, name));
            }
            if !fence() {
                return Err(ApplyError::Fence);
            }
            fs::mkdirat(&handle, name, Mode::RWXU).map_err(|_| ApplyError::Target)?;
            *changed = true;
        }
        handle = File::from(
            fs::openat(&handle, name, DIRECTORY, Mode::empty()).map_err(|_| ApplyError::Target)?,
        );
    }
    Err(ApplyError::Target)
}

struct Existing {
    content: String,
    mode: Mode,
}

fn read(parent: Option<&File>, name: &str, max: u64) -> Result<Option<Existing>, ApplyError> {
    let Some(parent) = parent else {
        return Ok(None);
    };
    if !present(parent, name)? {
        return Ok(None);
    }
    let stat =
        fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| ApplyError::Target)?;
    if fs::FileType::from_raw_mode(stat.st_mode) != fs::FileType::RegularFile {
        return Err(ApplyError::Target);
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file =
        File::from(fs::openat(parent, name, flags, Mode::empty()).map_err(|_| ApplyError::Target)?);
    let metadata = file.metadata().map_err(|_| ApplyError::Io)?;
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.mode() & 0o7000 != 0 {
        return Err(ApplyError::Target);
    }
    if metadata.len() > max {
        return Err(ApplyError::Limit);
    }
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ApplyError::Io)?;
    if bytes.len() as u64 > max {
        return Err(ApplyError::Limit);
    }
    if bytes.contains(&0) {
        return Err(ApplyError::Target);
    }
    let content = String::from_utf8(bytes).map_err(|_| ApplyError::Target)?;
    Ok(Some(Existing {
        content,
        mode: Mode::from_raw_mode(
            (metadata.mode() & 0o777)
                .try_into()
                .map_err(|_| ApplyError::Target)?,
        ),
    }))
}

pub(super) fn capture(
    workspace: RunWorkspace,
    paths: Vec<String>,
    max_file: u64,
    mut remaining: u64,
    grant: WritableGrant,
) -> Result<TargetSnapshot, ApplyError> {
    let root = directory(&workspace.path)?;
    let mut snap = TargetSnapshot {
        workspace,
        grant,
        max_file_bytes: max_file,
        max_total_bytes: remaining,
        baseline: Default::default(),
        readable: Default::default(),
        root_identity: identity(&root)?,
    };
    for path in paths {
        let (parent, name) = parent_of(&root, &path, false, &mut false, &|| true)?;
        let data = read(parent.as_ref(), name, max_file.min(remaining))?;
        let hash = data
            .as_ref()
            .map(|f| Sha256Digest::of(f.content.as_bytes()));
        if let Some(file) = data {
            remaining -= file.content.len() as u64;
            if grant.read_files {
                snap.readable.insert(path.clone(), file.content);
            }
        }
        snap.baseline.insert(path, hash);
    }
    Ok(snap)
}

fn verify(
    parent: Option<&File>,
    name: &str,
    maximum: u64,
    expected: Option<Sha256Digest>,
) -> Result<Option<Mode>, ApplyError> {
    let existing = read(parent, name, maximum)?;
    if existing
        .as_ref()
        .map(|f| Sha256Digest::of(f.content.as_bytes()))
        != expected
    {
        return Err(ApplyError::Target);
    }
    Ok(existing.map(|f| f.mode))
}

pub(super) fn publish(
    path: &str,
    owner: (u64, u64),
    maximum: u64,
    proposal: &AdmittedProposal,
    fence: impl Fn() -> bool,
) -> Result<(), ApplyError> {
    let root = directory(path)?;
    if identity(&root)? != owner {
        return Err(ApplyError::Owner);
    }
    let mut changed = false;
    let mut publish_all = || -> Result<(), ApplyError> {
        // Refuse a stale member before publishing any part of the proposal.
        for file in proposal.files() {
            let (parent, name) = parent_of(&root, &file.path, false, &mut changed, &fence)?;
            verify(parent.as_ref(), name, maximum, file.expected_sha256)?;
        }
        for file in proposal.files() {
            if !fence() {
                return Err(ApplyError::Fence);
            }
            let (parent, name) = parent_of(&root, &file.path, true, &mut changed, &fence)?;
            let parent = parent.ok_or(ApplyError::Target)?;
            let mode = verify(Some(&parent), name, maximum, file.expected_sha256)?;
            let temp_name = format!(".vibemux-stage-{}", Uuid::new_v4().simple());
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let mut temp = File::from(
                fs::openat(&parent, temp_name.as_str(), flags, Mode::RUSR | Mode::WUSR)
                    .map_err(|_| ApplyError::Io)?,
            );
            let mut stage = || -> Result<(), ApplyError> {
                temp.write_all(file.content.as_bytes())
                    .map_err(|_| ApplyError::Io)?;
                if let Some(mode) = mode {
                    fs::fchmod(&temp, mode).map_err(|_| ApplyError::Io)?;
                }
                temp.sync_all().map_err(|_| ApplyError::Io)?;
                if identity(&directory(path)?)? != owner {
                    return Err(ApplyError::Owner);
                }
                let (current, _) = parent_of(&root, &file.path, false, &mut false, &fence)?;
                if identity(current.as_ref().ok_or(ApplyError::Target)?)? != identity(&parent)? {
                    return Err(ApplyError::Target);
                }
                verify(Some(&parent), name, maximum, file.expected_sha256)?;
                if !fence() {
                    return Err(ApplyError::Fence);
                }
                // Existing-file replacement assumes the daemon is the sole
                // authorized writer to this private worktree. New files
                // additionally use APFS/Darwin no-clobber publication.
                if mode.is_some() {
                    fs::renameat(&parent, temp_name.as_str(), &parent, name)
                        .map_err(|_| ApplyError::Io)?;
                } else {
                    fs::renameat_with(
                        &parent,
                        temp_name.as_str(),
                        &parent,
                        name,
                        RenameFlags::NOREPLACE,
                    )
                    .map_err(|_| ApplyError::Target)?;
                }
                changed = true;
                parent.sync_all().map_err(|_| ApplyError::Io)
            };
            if let Err(error) = stage() {
                if let Err(cleanup) = fs::unlinkat(&parent, temp_name.as_str(), AtFlags::empty())
                    && cleanup != Errno::NOENT
                {
                    return Err(ApplyError::OutcomeUnknown);
                }
                return Err(error);
            }
        }
        if !fence() {
            return Err(ApplyError::Fence);
        }
        Ok(())
    };
    match publish_all() {
        Err(_) if changed => Err(ApplyError::OutcomeUnknown),
        result => result,
    }
}
