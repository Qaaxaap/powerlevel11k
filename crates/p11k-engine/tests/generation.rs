//! Shell-side generation checks. A wrong-generation ack must not become the prompt.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn temp_dir(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "p11k-generation-{name}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn write_ack(path: &Path, contents: &str) {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, contents).expect("write ack temp");
    std::fs::rename(&tmp, path).expect("rename ack");
}

fn template(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("templates")
        .join(name)
}

#[test]
fn zsh_ignores_an_ack_from_another_generation() {
    let dir = temp_dir("zsh");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let ack = dir.join("ack");
    let announce = dir.join("announce");
    let template = template("zsh/.zshrc");

    let ack_writer = ack.clone();
    let announce_writer = announce.clone();
    let writer = std::thread::spawn(move || {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            if let Ok(text) = std::fs::read_to_string(&announce_writer)
                && text.contains("h\t1\n")
            {
                // A stale ack from an older prompt arrives first. The shell must leave it in
                // place, notice the generation mismatch, and keep waiting for generation 1.
                write_ack(&ack_writer, "5\n0\n1\nWRONG\n\n1\n999\n");
                let deadline = Instant::now() + Duration::from_millis(150);
                while Instant::now() < deadline {
                    assert!(
                        ack_writer.exists(),
                        "the shell deleted the stale ack before the matching ack arrived"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
                write_ack(&ack_writer, "2\n0\n1\nRIGHT\n\n1\n1\n");
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the shell did not announce a request");
    });

    let output = Command::new("zsh")
        .args([
            "-f",
            "-c",
            r#"source "$1"; _p11k_prompt; print -r -- "PROMPT=<$PROMPT>""#,
            // `zsh -c` consumes the first operand as $0 and the next as $1.
            "p11k-generation-test",
        ])
        .arg(&template)
        // The template test starts with only the variables it sets; an outer p11k or terminal
        // session must not affect the generation handshake.
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
        .env("HOME", &home)
        .env("P11K_ZDOTDIR", &home)
        .env("P11K_USER_RC", "/dev/null")
        .env("P11K_ACK", &ack)
        .env("P11K_ANNOUNCE", &announce)
        .env("TERM", "screen")
        .output()
        .expect("run zsh");
    writer.join().expect("ack writer");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "zsh failed: {stdout:?}");
    assert!(
        stdout.contains("RIGHT"),
        "the matching ack was not installed: {stdout:?}"
    );
    assert!(
        !stdout.contains("WRONG"),
        "the wrong-generation ack was installed: {stdout:?}"
    );
    assert!(
        !ack.exists(),
        "the matching ack should be removed after it is installed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
