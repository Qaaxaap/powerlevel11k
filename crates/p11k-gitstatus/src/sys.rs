//! Low-level filesystem and libgit2 helpers for the hot scan path.
//!
//! `unsafe` is confined to this module. The `statat` call goes through `rustix`; the only raw FFI
//! is `git_repository_hashfile`, which libgit2 2.0 provides but `git2-rs` does not bind. The
//! declaration mirrors `git2/repository.h` and is linked against the vendored libgit2 that `git2`
//! already builds. Keeping the hash in libgit2 makes content confirmation follow the repository's
//! object format (SHA-1 or SHA-256) and libgit2's built-in eol/ident attribute filters. External
//! clean filter drivers are not executed; libgit2 does not run them.

use std::ffi::{CString, OsStr, c_char, c_int, c_void};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use git2::{Binding, ObjectFormat, ObjectType, Oid, Repository};
use rustix::fs::{AtFlags, Mode, OFlags, Stat};

use crate::error::{Error, Result};

/// Stat fields compared against the index. The index stores them truncated to 32 bits for
/// inode/size/mtime seconds; see [`DiskStat::from_stat`] and the comparison helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DiskStat {
    pub(crate) ctime_sec: i64,
    pub(crate) ctime_nsec: i64,
    pub(crate) mtime_sec: i64,
    pub(crate) mtime_nsec: i64,
    pub(crate) dev: u64,
    pub(crate) ino: u64,
    pub(crate) uid: u32,
    pub(crate) gid: u32,
    pub(crate) size: u64,
    pub(crate) mode: u32,
}

impl DiskStat {
    // libc exposes the same `st_ctime`, `st_mtime` and `*_nsec` fields on Linux and macOS now;
    // only the integer widths of some fields differ, so the casts are intentional on one or the
    // other platform.
    #[allow(clippy::unnecessary_cast)]
    pub(crate) fn from_stat(st: &Stat) -> Self {
        Self {
            ctime_sec: st.st_ctime as i64,
            ctime_nsec: st.st_ctime_nsec as i64,
            mtime_sec: st.st_mtime as i64,
            mtime_nsec: st.st_mtime_nsec as i64,
            dev: st.st_dev as u64,
            ino: st.st_ino as u64,
            uid: st.st_uid,
            gid: st.st_gid,
            size: st.st_size as u64,
            mode: st.st_mode as u32,
        }
    }
}

/// Directory metadata used to decide whether an untracked directory cache entry is still valid.
/// Mode and ctime are included so a permission/ACL change or chmod invalidates the cached listing
/// even when the directory mtime stays the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DirStamp {
    pub(crate) mtime_sec: i64,
    pub(crate) mtime_nsec: i64,
    pub(crate) ctime_sec: i64,
    pub(crate) ctime_nsec: i64,
    pub(crate) ino: u64,
    pub(crate) dev: u64,
    pub(crate) mode: u32,
}

impl DirStamp {
    fn from_stat(st: &Stat) -> Self {
        let d = DiskStat::from_stat(st);
        Self {
            mtime_sec: d.mtime_sec,
            mtime_nsec: d.mtime_nsec,
            ctime_sec: d.ctime_sec,
            ctime_nsec: d.ctime_nsec,
            ino: d.ino,
            dev: d.dev,
            mode: d.mode,
        }
    }
}

/// Open the worktree root as a directory descriptor. All stat calls in the tracked scan are
/// relative to this descriptor, so no path is allocated per file on the hot path.
pub(crate) fn open_root(workdir: &Path) -> std::io::Result<OwnedFd> {
    rustix::fs::open(
        workdir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(std::io::Error::from)
}

/// Stat a NUL-terminated path relative to `root`, without following symlinks.
pub(crate) fn stat_at(root: &OwnedFd, rel_nul: &[u8]) -> std::io::Result<Stat> {
    let c = std::ffi::CStr::from_bytes_with_nul(rel_nul)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    rustix::fs::statat(root, c, AtFlags::SYMLINK_NOFOLLOW).map_err(std::io::Error::from)
}

/// Whether every component of `rel` names a real directory (never a symlink). Each prefix is
/// stat'ed with `AT_SYMLINK_NOFOLLOW` after its ancestors were already verified, so a tracked
/// directory replaced by a symlink is detected before any tracked file beneath it is stat'ed or
/// hashed. Missing paths and non-directory components return false; a prefix that cannot be
/// inspected (for example EACCES) is treated as a directory so the per-file stat reports it.
pub(crate) fn is_real_dir(root: &OwnedFd, rel: &[u8]) -> bool {
    let mut prefix: Vec<u8> = Vec::new();
    let mut any = false;
    for component in rel.split(|&byte| byte == b'/') {
        if component.is_empty() {
            continue;
        }
        any = true;
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        prefix.extend_from_slice(component);
        let mut nul = prefix.clone();
        nul.push(0);
        match stat_at(root, &nul) {
            Ok(st) => {
                if st.st_mode & 0o170000 != 0o040000 {
                    return false;
                }
            }
            Err(error) => {
                if matches!(
                    error.raw_os_error(),
                    Some(libc::ENOENT) | Some(libc::ENOTDIR) | Some(libc::ELOOP)
                ) {
                    return false;
                }
                return true;
            }
        }
    }
    // Empty `rel` is the worktree root: `open_root` already opened it as a directory.
    let _ = any;
    true
}

/// Stat the worktree root itself, for its directory mtime.
pub(crate) fn stat_root(root: &OwnedFd) -> std::io::Result<DirStamp> {
    rustix::fs::fstat(root)
        .map(|st| DirStamp::from_stat(&st))
        .map_err(std::io::Error::from)
}

/// Turn a `stat` result into the cache/index comparison form.
pub(crate) fn disk_stat(st: &Stat) -> DiskStat {
    DiskStat::from_stat(st)
}

pub(crate) fn dir_stamp(st: &Stat) -> DirStamp {
    DirStamp::from_stat(st)
}

#[repr(C)]
struct RawOid {
    kind: u8,
    id: [u8; 32],
}

// SAFETY: the declaration matches libgit2 2.0's `git_repository_hashfile` signature and the
// vendored static library provides the symbol; the one call site in `hash_worktree_file` passes a
// live repository handle, valid C strings and a correctly laid-out `git_oid` output.
//
// `git_repository_hashfile` is declared in git2/repository.h and exported by the vendored
// libgit2. `git2-rs` does not wrap it. The argument types are: git_oid* out, git_repository* repo
// (opaque pointer), const char* path, git_object_t (C int), const char* as_path.
unsafe extern "C" {
    fn git_repository_hashfile(
        out: *mut RawOid,
        repo: *mut c_void,
        path: *const c_char,
        kind: c_int,
        as_path: *const c_char,
    ) -> c_int;
}

// GIT_OBJECT_BLOB from git2/object.h.
const GIT_OBJECT_BLOB: c_int = 3;

/// Hash a regular file using the repository's filters and object format, without writing to the
/// object database. `rel` is worktree-relative, without a leading slash or NUL.
pub(crate) fn hash_worktree_file(repo: &Repository, rel: &[u8]) -> Result<Oid> {
    let path = CString::new(rel).map_err(|_| Error::Io {
        path: Path::new(OsStr::from_bytes(rel)).to_path_buf(),
        source: std::io::Error::from(std::io::ErrorKind::InvalidInput),
    })?;
    let mut out = RawOid {
        kind: 0,
        id: [0u8; 32],
    };
    // SAFETY: `repo` is a live repository handle; `path` and the same path as `as_path` are valid
    // C strings for the duration of the call; `out` is a stack `git_oid` with the C layout.
    let rc = unsafe {
        git_repository_hashfile(
            &mut out,
            repo.raw().cast::<c_void>(),
            path.as_ptr(),
            GIT_OBJECT_BLOB,
            path.as_ptr(),
        )
    };
    if rc != 0 {
        return Err(Error::Git(git2::Error::from_str(&format!(
            "git_repository_hashfile failed for {}",
            Path::new(OsStr::from_bytes(rel)).display()
        ))));
    }
    let len = match repo.object_format() {
        ObjectFormat::Sha1 => 20,
        ObjectFormat::Sha256 => 32,
        _ => {
            return Err(Error::Git(git2::Error::from_str(
                "unsupported repository object format",
            )));
        }
    };
    Oid::from_bytes(&out.id[..len]).map_err(Error::Git)
}

/// Hash a symlink as the blob that contains its target bytes. libgit2 treats the link target as
/// the blob contents and does not follow the link.
pub(crate) fn hash_symlink(repo: &Repository, workdir: &Path, rel: &[u8]) -> Result<Oid> {
    let path = workdir.join(OsStr::from_bytes(rel));
    let target = std::fs::read_link(&path).map_err(|e| Error::io(&path, e))?;
    Oid::hash_object_ext(
        ObjectType::Blob,
        target.as_os_str().as_bytes(),
        repo.object_format(),
    )
    .map_err(Error::Git)
}

/// Convert the index's 32-bit size view into the value Git compares (`munge_st_size`).
pub(crate) fn munge_st_size(size: u64) -> u32 {
    let truncated = size as u32;
    if truncated == 0 && size != 0 {
        0x8000_0000
    } else {
        truncated
    }
}

/// Strip the password and username from a URL for display and remote-icon matching.
///
/// Only the `scheme://userinfo@host` form is rewritten. SCP-style `user@host:path` URLs keep the
/// username because it is not a secret in that form.
pub(crate) fn strip_url_credentials(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let authority_start = scheme_end + 3;
    let authority_end = url[authority_start..]
        .find(['/', '?', '#'])
        .map(|i| authority_start + i)
        .unwrap_or(url.len());
    let authority = &url[authority_start..authority_end];
    let Some(at) = authority.rfind('@') else {
        return url.to_string();
    };
    let mut out = String::with_capacity(url.len());
    out.push_str(&url[..authority_start]);
    out.push_str(&authority[at + 1..]);
    out.push_str(&url[authority_end..]);
    out
}
