//! Index snapshot and directory tree for the worktree scan.
//!
//! The tree mirrors the index's path set, not the working tree: every directory that is tracked
//! (or an ancestor of a tracked path) gets a node, and each node lists the tracked file names and
//! subdirectory names it contains. The heat of the scan is one `statat` per tracked file plus one
//! `statat` per directory; `readdir` runs only for directories whose cached mtime stamp no longer
//! matches.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use git2::{Index as GitIndex, IndexEntryExtendedFlag, IndexEntryFlag, Oid};

use crate::sys::{DirStamp, DiskStat, disk_stat};

/// One index entry copied out of libgit2. Paths carry a trailing NUL so `statat` can pass the
/// bytes straight to the kernel without allocating.
#[derive(Clone, Debug)]
pub(crate) struct IndexEntry {
    pub(crate) path: Vec<u8>,
    pub(crate) ctime_sec: i64,
    pub(crate) ctime_nsec: i64,
    pub(crate) mtime_sec: i64,
    pub(crate) mtime_nsec: i64,
    pub(crate) ino: u32,
    pub(crate) file_size: u32,
    pub(crate) mode: u32,
    pub(crate) oid: Oid,
    pub(crate) stage: u16,
    pub(crate) flags: u16,
    pub(crate) flags_extended: u16,
}

impl IndexEntry {
    fn from_git(e: &git2::IndexEntry, path: Vec<u8>) -> Self {
        let idx = |t: git2::IndexTime| (i64::from(t.seconds()), i64::from(t.nanoseconds()));
        let (ctime_sec, ctime_nsec) = idx(e.ctime);
        let (mtime_sec, mtime_nsec) = idx(e.mtime);
        Self {
            path,
            ctime_sec,
            ctime_nsec,
            mtime_sec,
            mtime_nsec,
            ino: e.ino,
            file_size: e.file_size,
            mode: e.mode,
            oid: e.id,
            stage: (e.flags >> 12) & 0x3,
            flags: e.flags,
            flags_extended: e.flags_extended,
        }
    }

    pub(crate) fn is_conflict(&self) -> bool {
        self.stage != 0
    }

    pub(crate) fn is_skip_worktree(&self) -> bool {
        self.flags_extended & IndexEntryExtendedFlag::SKIP_WORKTREE.bits() != 0
    }

    pub(crate) fn is_assume_unchanged(&self) -> bool {
        self.flags & IndexEntryFlag::VALID.bits() != 0
    }

    pub(crate) fn is_intent_to_add(&self) -> bool {
        self.flags_extended & IndexEntryExtendedFlag::INTENT_TO_ADD.bits() != 0
    }

    pub(crate) fn is_gitlink(&self) -> bool {
        self.mode == 0o160000
    }

    pub(crate) fn is_symlink(&self) -> bool {
        self.mode == 0o120000
    }
}

/// A path that is tracked in the index. `entry` points at the stage-0 stat entry; a conflicted
/// path with no stage-0 entry remains tracked for untracked-directory matching but has no file
/// stat to perform.
#[derive(Debug)]
pub(crate) struct Tracked {
    pub(crate) path: Vec<u8>,
    pub(crate) name: Vec<u8>,
    pub(crate) entry: Option<usize>,
}

/// One tracked directory in the index tree.
#[derive(Debug)]
pub(crate) struct Dir {
    /// Repository-relative path with a trailing '/', NUL-terminated. Root is `[0]`.
    pub(crate) path_nul: Vec<u8>,
    /// Depth below the root (root = 0).
    pub(crate) depth: usize,
    /// Indices into [`IndexTree::tracked`] for files directly in this directory.
    pub(crate) files: Vec<usize>,
    /// Names of direct subdirectories that contain tracked entries.
    pub(crate) subdirs: Vec<Vec<u8>>,
    /// Untracked-cache state: mtime/identity of the directory when `untracked` was produced.
    pub(crate) stamp: Option<DirStamp>,
    /// Direct untracked entries found by the last `readdir`, relative to the worktree. Directory
    /// entries end in '/'. Only populated when untracked scanning was requested.
    pub(crate) untracked: Vec<Vec<u8>>,
    /// Whether `untracked` was produced by an untracked scan (an empty vector is then meaningful).
    pub(crate) untracked_ready: bool,
}

impl Dir {
    /// Directory path relative to the worktree, without a trailing slash; empty for the root.
    pub(crate) fn rel(&self) -> &[u8] {
        if self.path_nul.len() <= 1 {
            &[]
        } else {
            &self.path_nul[..self.path_nul.len() - 2]
        }
    }

    /// Absolute filesystem path of this directory below `workdir`.
    pub(crate) fn abs_path(&self, workdir: &Path) -> PathBuf {
        let rel = self.rel();
        if rel.is_empty() {
            workdir.to_path_buf()
        } else {
            workdir.join(OsStr::from_bytes(rel))
        }
    }
}

/// Modification fingerprint of one cache-relevant file: mtime seconds, mtime nanoseconds, size.
pub(crate) type FileStamp = (i64, i64, u64);

/// Fingerprint of `.git/index` used to decide whether the parsed tree and staged cache are still
/// valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct IndexFingerprint {
    pub(crate) ctime_sec: i64,
    pub(crate) ctime_nsec: i64,
    pub(crate) mtime_sec: i64,
    pub(crate) mtime_nsec: i64,
    pub(crate) size: u64,
    pub(crate) ino: u64,
    pub(crate) dev: u64,
}

/// Fingerprint of the shared ignore files that are not covered by a directory's own mtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct IgnoreStamp {
    pub(crate) info_exclude: Option<(i64, i64, u64)>,
    pub(crate) global_exclude: Option<(i64, i64, u64)>,
}

impl IgnoreStamp {
    pub(crate) fn of_path(path: &Path) -> Option<FileStamp> {
        use std::os::unix::fs::MetadataExt;
        let md = std::fs::symlink_metadata(path).ok()?;
        Some((md.mtime(), md.mtime_nsec(), md.size()))
    }
}

/// Fingerprint of the attribute files that affect content confirmation. A change to any of them
/// clears the verified-content cache; otherwise a filter or eol change could leave a cached
/// clean/dirty verdict stale. Root and tracked nested `.gitattributes` files and
/// `.git/info/attributes` are covered; an untracked nested `.gitattributes` is not part of the
/// index and is not observed unless a later scan sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AttrStamp {
    pub(crate) files: Vec<(Vec<u8>, Option<FileStamp>)>,
    pub(crate) info_attributes: Option<FileStamp>,
}

/// Summary fields that come from the whole index, including conflict stages.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct IndexSummary {
    pub(crate) index_size: usize,
    pub(crate) skip_worktree: usize,
    pub(crate) assume_unchanged: usize,
}

/// Parsed index: tracked paths, stage-0 entries, directory tree and flag summary.
#[derive(Debug)]
pub(crate) struct IndexTree {
    pub(crate) tracked: Vec<Tracked>,
    pub(crate) entries: Vec<IndexEntry>,
    pub(crate) dirs: Vec<Dir>,
    pub(crate) summary: IndexSummary,
    pub(crate) fingerprint: Option<IndexFingerprint>,
    /// Index file mtime used for racy-entry detection; `None` when the index file is absent.
    pub(crate) index_mtime: Option<(i64, i64)>,
    pub(crate) ignore_stamp: IgnoreStamp,
}

impl IndexTree {
    pub(crate) fn build(
        git_index: &GitIndex,
        fingerprint: Option<IndexFingerprint>,
        index_mtime: Option<(i64, i64)>,
        ignore_stamp: IgnoreStamp,
    ) -> Self {
        let mut tracked: Vec<Tracked> = Vec::with_capacity(git_index.len());
        let mut entries: Vec<IndexEntry> = Vec::with_capacity(git_index.len());
        let mut summary = IndexSummary {
            index_size: git_index.len(),
            ..IndexSummary::default()
        };
        for e in git_index.iter() {
            if e.flags_extended & IndexEntryExtendedFlag::SKIP_WORKTREE.bits() != 0 {
                summary.skip_worktree += 1;
            }
            if e.flags & IndexEntryFlag::VALID.bits() != 0 {
                summary.assume_unchanged += 1;
            }
            let mut path = e.path.clone();
            let name = path
                .iter()
                .rposition(|&b| b == b'/')
                .map(|i| path[i + 1..].to_vec())
                .unwrap_or_else(|| path.clone());
            path.push(0);
            let path_plain = &path[..path.len() - 1];
            let is_new = tracked
                .last()
                .map(|t| t.path.as_slice() != path_plain)
                .unwrap_or(true);
            if is_new {
                tracked.push(Tracked {
                    path: path_plain.to_vec(),
                    name: name.clone(),
                    entry: None,
                });
            }
            if ((e.flags >> 12) & 0x3) == 0 {
                let slot = entries.len();
                entries.push(IndexEntry::from_git(&e, path));
                if is_new {
                    tracked.last_mut().expect("just pushed").entry = Some(slot);
                }
            }
        }
        let dirs = build_dirs(&tracked);
        Self {
            tracked,
            entries,
            dirs,
            summary,
            fingerprint,
            index_mtime,
            ignore_stamp,
        }
    }

    /// Split directories into contiguous shards balanced by weight. Returns a range into
    /// `self.dirs` for every worker. A shard always contains at least one directory.
    pub(crate) fn shard_ranges(&self, threads: usize) -> Vec<(usize, usize)> {
        let dirs = &self.dirs;
        if dirs.is_empty() {
            return Vec::new();
        }
        let threads = threads.max(1).min(dirs.len());
        if threads == 1 {
            return vec![(0, dirs.len())];
        }
        let weights: Vec<usize> = dirs
            .iter()
            .map(|d| d.files.len() + d.subdirs.len() + 1)
            .collect();
        let total: usize = weights.iter().sum();
        let target = (total / threads).max(1);
        let mut ranges = Vec::with_capacity(threads);
        let mut start = 0usize;
        let mut weight = 0usize;
        for (i, w) in weights.iter().enumerate() {
            weight += *w;
            let remaining_dirs = dirs.len() - 1 - i;
            let remaining_shards = threads - 1 - ranges.len();
            let hit_target = weight >= target && ranges.len() + 1 < threads;
            let must_split = remaining_shards > 0 && remaining_dirs <= remaining_shards;
            if (hit_target || must_split) && i + 1 > start {
                ranges.push((start, i + 1));
                start = i + 1;
                weight = 0;
            }
        }
        if start < dirs.len() {
            ranges.push((start, dirs.len()));
        }
        ranges
    }
}

fn build_dirs(tracked: &[Tracked]) -> Vec<Dir> {
    let mut dirs = vec![Dir {
        path_nul: vec![0],
        depth: 0,
        files: Vec::new(),
        subdirs: Vec::new(),
        stamp: None,
        untracked: Vec::new(),
        untracked_ready: false,
    }];
    let mut index: HashMap<Vec<u8>, usize> = HashMap::new();
    index.insert(Vec::new(), 0);
    for (ti, t) in tracked.iter().enumerate() {
        let mut parent = 0usize;
        let mut start = 0usize;
        while let Some(pos) = t.path[start..].iter().position(|&b| b == b'/') {
            let slash = start + pos;
            let dir_rel = t.path[..slash].to_vec();
            let child = if let Some(&existing) = index.get(&dir_rel) {
                existing
            } else {
                let depth = dir_rel.iter().filter(|&&b| b == b'/').count() + 1;
                let name_start = dir_rel
                    .iter()
                    .rposition(|&b| b == b'/')
                    .map(|p| p + 1)
                    .unwrap_or(0);
                let name = dir_rel[name_start..].to_vec();
                let mut path_nul = dir_rel.clone();
                path_nul.push(b'/');
                path_nul.push(0);
                let child = dirs.len();
                dirs.push(Dir {
                    path_nul,
                    depth,
                    files: Vec::new(),
                    subdirs: Vec::new(),
                    stamp: None,
                    untracked: Vec::new(),
                    untracked_ready: false,
                });
                dirs[parent].subdirs.push(name);
                index.insert(dir_rel, child);
                child
            };
            parent = child;
            start = slash + 1;
        }
        dirs[parent].files.push(ti);
    }
    for d in &mut dirs {
        d.subdirs.sort();
    }
    dirs
}

/// Compare a directory entry name with a tracked-file name using the repository's case rules.
pub(crate) fn cmp_name(a: &[u8], b: &[u8], case_sensitive: bool) -> std::cmp::Ordering {
    if case_sensitive {
        return a.cmp(b);
    }
    let n = a.len().min(b.len());
    for i in 0..n {
        let x = a[i].to_ascii_lowercase();
        let y = b[i].to_ascii_lowercase();
        if x != y {
            return x.cmp(&y);
        }
    }
    a.len().cmp(&b.len())
}

/// Whether an index entry's stat fields match the on-disk stat under the repository's
/// `core.filemode` / `core.symlinks` / `core.trustctime` policy.
///
/// This is only the quick rejection test. A mismatch (or a racy match) is confirmed by hashing
/// the file, because index stat fields can be stale after a copy or restore while the content is
/// identical.
pub(crate) fn stat_matches(entry: &IndexEntry, st: &DiskStat, caps: &Caps) -> bool {
    if entry.is_conflict() {
        return false;
    }
    // Git also compares device, uid and gid. Repositories are routinely copied between
    // filesystems, clones and containers, which changes `st_dev` (and ownership) for every file
    // without changing content. Treating those fields as dirty would force a content hash of the
    // whole tree on the first prompt (`nixpkgs` took 2.5s instead of ~30ms). The quick test keeps
    // ctime: a content rewrite restores mtime and size in some workflows, and ctime still changes.
    // `core.trustctime=false` disables that check, matching git. Fields in the index are compared
    // with git's truncation rules for inode and mtime.
    let ino_ok = entry.ino == 0 || entry.ino == st.ino as u32;
    let ctime_ok = if caps.trust_ctime {
        (entry.ctime_sec as u64) == (st.ctime_sec as u64)
            && (entry.ctime_nsec == 0 || entry.ctime_nsec == st.ctime_nsec)
    } else {
        true
    };
    let mtime_ok = (entry.mtime_sec as u32) == (st.mtime_sec as u32)
        && (entry.mtime_nsec == 0 || entry.mtime_nsec == st.mtime_nsec);
    let fsize_ok = entry.file_size == crate::sys::munge_st_size(st.size);
    ino_ok && ctime_ok && mtime_ok && fsize_ok && mode_matches(entry, st, caps)
}

/// Whether the index mode and on-disk mode agree under `core.filemode` / `core.symlinks`.
pub(crate) fn mode_matches(entry: &IndexEntry, st: &DiskStat, caps: &Caps) -> bool {
    // The index stores a symlink as mode 120000, while the kernel reports 120777 for the link
    // itself. Normalize symlink permissions away before comparing; regular files keep their
    // executable bit when core.filemode is on.
    let expected_mode = if !caps.has_symlinks && entry.is_symlink() {
        0o100644
    } else if entry.is_symlink() {
        0o120000
    } else {
        entry.mode
    };
    let disk_mode = if st.mode & 0o170000 == 0o120000 {
        0o120000
    } else {
        st.mode
    };
    if caps.trust_filemode {
        expected_mode == disk_mode
    } else {
        (expected_mode & 0o170000) == (disk_mode & 0o170000)
    }
}

/// Whether a stat-matching entry is racily clean and must still be content-checked. Git treats an
/// entry as racy when its mtime is at or after the index file's mtime: a same-second rewrite can
/// hide a content change from the stat fields.
pub(crate) fn is_racy(entry: &IndexEntry, index_mtime: Option<(i64, i64)>) -> bool {
    let Some((sec, nsec)) = index_mtime else {
        return false;
    };
    (entry.mtime_sec, entry.mtime_nsec) >= (sec, nsec)
}

/// Repository config switches that affect the tracked-file comparison.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Caps {
    pub(crate) trust_filemode: bool,
    pub(crate) has_symlinks: bool,
    pub(crate) case_sensitive: bool,
    pub(crate) trust_ctime: bool,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            trust_filemode: true,
            has_symlinks: true,
            case_sensitive: true,
            trust_ctime: true,
        }
    }
}

/// Read the filesystem-policy config values from a repository config snapshot.
pub(crate) fn read_caps(cfg: &git2::Config) -> Caps {
    let get_bool = |name: &str, default: bool| cfg.get_bool(name).unwrap_or(default);
    Caps {
        trust_filemode: get_bool("core.filemode", true),
        has_symlinks: get_bool("core.symlinks", true),
        case_sensitive: !get_bool("core.ignorecase", false),
        trust_ctime: get_bool("core.trustctime", true),
    }
}

/// Stat the index file and return its fingerprint and mtime.
pub(crate) fn index_fingerprint(
    repo_path: &Path,
) -> (Option<IndexFingerprint>, Option<(i64, i64)>) {
    use std::os::unix::fs::MetadataExt;
    let path = repo_path.join("index");
    let Ok(md) = std::fs::symlink_metadata(&path) else {
        return (None, None);
    };
    let mtime_sec = md.mtime();
    let mtime_nsec = md.mtime_nsec();
    (
        Some(IndexFingerprint {
            ctime_sec: md.ctime(),
            ctime_nsec: md.ctime_nsec(),
            mtime_sec,
            mtime_nsec,
            size: md.size(),
            ino: md.ino(),
            dev: md.dev(),
        }),
        Some((mtime_sec, mtime_nsec)),
    )
}

/// Turn a `rustix` stat into the cache comparison form.
pub(crate) fn disk_stat_of(st: &rustix::fs::Stat) -> DiskStat {
    disk_stat(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::munge_st_size;
    use git2::Oid;

    fn zero_oid() -> Oid {
        Oid::from_bytes(&[0u8; 20]).expect("zero oid")
    }

    fn disk(mtime: i64, ctime: i64, ino: u64, size: u64, mode: u32) -> DiskStat {
        DiskStat {
            ctime_sec: ctime,
            ctime_nsec: 100,
            mtime_sec: mtime,
            mtime_nsec: 200,
            dev: 99,
            ino,
            uid: 0,
            gid: 0,
            size,
            mode,
        }
    }

    fn entry(mode: u32, oid: Oid) -> IndexEntry {
        IndexEntry {
            path: b"f\0".to_vec(),
            ctime_sec: 10,
            ctime_nsec: 100,
            mtime_sec: 20,
            mtime_nsec: 200,
            ino: 7,
            file_size: 3,
            mode,
            oid,
            stage: 0,
            flags: 0,
            flags_extended: 0,
        }
    }

    #[test]
    fn munge_st_size_matches_git() {
        assert_eq!(munge_st_size(0), 0);
        assert_eq!(munge_st_size(1), 1);
        assert_eq!(munge_st_size(0xffff_ffff), 0xffff_ffff);
        assert_eq!(munge_st_size(1 << 32), 0x8000_0000);
        assert_eq!(munge_st_size(2 << 32), 0x8000_0000);
        assert_eq!(munge_st_size((1 << 32) + 7), 7);
    }

    #[test]
    fn racy_check_compares_mtime_with_index_mtime() {
        let mut e = entry(0o100644, zero_oid());
        e.mtime_sec = 100;
        e.mtime_nsec = 0;
        assert!(!is_racy(&e, None));
        assert!(!is_racy(&e, Some((100, 1))));
        assert!(is_racy(&e, Some((100, 0))));
        assert!(is_racy(&e, Some((99, 999))));
        assert!(
            !is_racy(&e, Some((101, 0))),
            "an index newer than the entry is not racy"
        );
    }

    #[test]
    fn stat_match_uses_ctime_and_ignores_device_and_ownership() {
        let e = entry(0o100644, zero_oid());
        let matching = disk(20, 10, 7, 3, 0o100644);
        assert!(stat_matches(&e, &matching, &Caps::default()));
        // A different device alone is accepted: copied repositories change st_dev for every file.
        let mut moved = matching;
        moved.dev = 1234;
        assert!(stat_matches(&e, &moved, &Caps::default()));
        // A ctime change alone is a candidate: a same-size rewrite with restored mtime is then
        // caught by content confirmation.
        let mut touched = matching;
        touched.ctime_sec = 11;
        assert!(!stat_matches(&e, &touched, &Caps::default()));
        let no_ctime = Caps {
            trust_ctime: false,
            ..Caps::default()
        };
        assert!(stat_matches(&e, &touched, &no_ctime));
        let mut wrong_inode = matching;
        wrong_inode.ino = 8;
        assert!(!stat_matches(&e, &wrong_inode, &Caps::default()));
        let mut wrong_size = matching;
        wrong_size.size = 4;
        assert!(!stat_matches(&e, &wrong_size, &Caps::default()));
    }

    #[test]
    fn filemode_and_symlink_comparison() {
        let regular = entry(0o100644, zero_oid());
        let mut executable = disk(20, 10, 7, 3, 0o100755);
        assert!(!mode_matches(&regular, &executable, &Caps::default()));
        let no_filemode = Caps {
            trust_filemode: false,
            ..Caps::default()
        };
        assert!(mode_matches(&regular, &executable, &no_filemode));
        executable.mode = 0o100644;
        assert!(mode_matches(&regular, &executable, &Caps::default()));

        let link = entry(0o120000, zero_oid());
        let mut link_stat = disk(20, 10, 7, 3, 0o120777);
        assert!(mode_matches(&link, &link_stat, &Caps::default()));
        // core.symlinks=false checks the link out as a regular file.
        let no_symlinks = Caps {
            has_symlinks: false,
            ..Caps::default()
        };
        assert!(!mode_matches(&link, &link_stat, &no_symlinks));
        link_stat.mode = 0o100644;
        assert!(mode_matches(&link, &link_stat, &no_symlinks));
    }

    #[test]
    fn name_comparison_respects_case_policy() {
        assert_eq!(
            cmp_name(b"File.txt", b"file.txt", true),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            cmp_name(b"File.txt", b"file.txt", false),
            std::cmp::Ordering::Equal
        );
        assert_eq!(cmp_name(b"a", b"ab", false), std::cmp::Ordering::Less);
    }
}
