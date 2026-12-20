//! Deterministic state-machine test: repeated worktree/index operations, a warm cache and a
//! fresh cache must agree, and the cached counts must agree with git's own porcelain counts
//! (with rename detection disabled, matching the p10k counting rules). Every query is also
//! checked to leave `.git/index` byte-identical.

mod common;

use common::{Fixture, query, unlimited};
use p11k_gitstatus::VcsCache;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn pick(&mut self, n: usize) -> usize {
        (self.next() as usize) % n
    }
}

fn git_status_counts(dir: &std::path::Path) -> (usize, usize, usize, usize) {
    let output = std::process::Command::new("git")
        .args([
            "-c",
            "diff.renames=false",
            "-c",
            "status.renames=false",
            "status",
            "--porcelain=v1",
        ])
        .current_dir(dir)
        .output()
        .expect("git status");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    let (mut staged, mut unstaged, mut untracked, mut conflicted) = (0, 0, 0, 0);
    for line in text.lines() {
        let bytes = line.as_bytes();
        if bytes.len() < 2 {
            continue;
        }
        let (x, y) = (bytes[0], bytes[1]);
        if x == b'?' && y == b'?' {
            untracked += 1;
            continue;
        }
        if matches!((x, y), (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D')) {
            conflicted += 1;
            continue;
        }
        if x != b' ' {
            staged += 1;
        }
        if y != b' ' {
            unstaged += 1;
        }
    }
    (staged, unstaged, untracked, conflicted)
}

#[test]
fn cache_matches_fresh_queries_and_git_porcelain_over_operations() {
    let f = Fixture::new();
    let names: Vec<String> = (0..12).map(|i| format!("f{i}.txt")).collect();
    for (i, name) in names.iter().enumerate() {
        f.write(name, &format!("initial {i}\n"));
    }
    f.commit("initial");
    let mut cache = VcsCache::new();
    let mut rng = Lcg(0x5eed_1234_abcd_9876);
    let mut created = 0usize;

    for step in 0..90 {
        match rng.pick(7) {
            0 => {
                let name = &names[rng.pick(names.len())];
                std::fs::write(
                    f.path().join(name),
                    format!("modified {step} with more text\n"),
                )
                .unwrap();
            }
            1 => {
                let name = format!("u{created}.txt");
                created += 1;
                std::fs::write(f.path().join(&name), format!("untracked {step}\n")).unwrap();
            }
            2 => {
                let candidates: Vec<String> = names
                    .iter()
                    .filter(|n| f.path().join(n).exists())
                    .cloned()
                    .collect();
                if !candidates.is_empty() {
                    let name = &candidates[rng.pick(candidates.len())];
                    std::fs::remove_file(f.path().join(name)).unwrap();
                }
            }
            3 => {
                f.git(&["add", "-A"]);
            }
            4 => {
                let staged = std::process::Command::new("git")
                    .args(["diff", "--cached", "--quiet"])
                    .current_dir(f.path())
                    .status()
                    .unwrap();
                if !staged.success() {
                    f.git(&["commit", "-q", "-m", &format!("step {step}")]);
                }
            }
            5 => {
                f.git(&["reset", "-q"]);
            }
            _ => {
                f.git(&["checkout", "-q", "--", "."]);
            }
        }

        // Queries must be read-only.
        let index = f.path().join(".git/index");
        let before = std::fs::read(&index).unwrap_or_default();
        let cached = query(&mut cache, f.path(), &unlimited()).expect("cached");
        let after = std::fs::read(&index).unwrap_or_default();
        assert_eq!(before, after, "step {step}: query modified .git/index");
        let fresh = query(&mut VcsCache::new(), f.path(), &unlimited()).expect("fresh");
        assert_eq!(
            cached, fresh,
            "step {step}: cached result diverged from a fresh query"
        );
        let (staged, unstaged, untracked, conflicted) = git_status_counts(f.path());
        assert_eq!(
            (
                cached.staged,
                cached.unstaged,
                cached.untracked,
                cached.conflicted
            ),
            (staged, unstaged, untracked, conflicted),
            "step {step}: our counts differ from git porcelain"
        );
        assert_eq!(
            cached.has_staged,
            p11k_gitstatus::Presence::from_count(staged)
        );
        assert_eq!(
            cached.has_unstaged,
            p11k_gitstatus::Presence::from_count(unstaged)
        );
        assert_eq!(
            cached.has_untracked,
            p11k_gitstatus::Presence::from_count(untracked)
        );
    }
}
