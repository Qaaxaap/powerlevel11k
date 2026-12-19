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
        // Run with a controlled environment; a nested p11k session or terminal integration
        // variable from the developer's shell must not change the startup path.
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
        .env("HOME", std::env::temp_dir())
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
