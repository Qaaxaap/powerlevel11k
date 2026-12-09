use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn an_invalid_explicit_config_is_reported_through_fluent() {
    let missing = std::env::temp_dir().join(format!(
        "p11k-no-such-config-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after the epoch")
            .as_nanos()
    ));

    let output = Command::new(env!("CARGO_BIN_EXE_p11k"))
        .arg("--config")
        .arg(&missing)
        // A nested p11k session would take the recursion fallback before reading the config.
        .env_remove("P11K_ENGINE")
        .env("P11K_LANG", "en")
        .output()
        .expect("run p11k");

    assert!(!output.status.success(), "p11k accepted a missing config");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!("p11k: stopped: cannot read {}", missing.display())),
        "the startup failure was not localized: {stderr:?}"
    );
    assert!(
        !stderr.contains("Error:"),
        "the raw anyhow error reached stderr: {stderr:?}"
    );
}
