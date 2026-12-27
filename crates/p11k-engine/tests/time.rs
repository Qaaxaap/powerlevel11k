//! End-to-end time segment tests under non-English LC_TIME and non-local time zones.

mod common;

use std::time::Duration;

use common::*;

const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "T[" }, { segment = "time" }, { text = "]" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.time.behavior]
format = "%Z %z %p"
"#;

fn start(tz: &str) -> Session {
    Session::start_with_config_and_env("zsh", CONFIG, &format!("TZ={tz} LC_TIME=it_IT.UTF-8"))
}

fn wait_for_zone(session: &Session, zone: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen
            .lines()
            .any(|line| line.contains("T[") && line.contains(zone))
    });
    let line = screen
        .lines()
        .find(|line| line.contains("T[") && line.contains(zone))
        .expect("time header");
    assert!(
        line.split_whitespace()
            .any(|word| word == "AM" || word == "PM"),
        "AM/PM must stay English under LC_TIME=it_IT.UTF-8; screen: {screen:?}"
    );
    screen
}

#[test]
fn renders_in_the_requested_zone_with_english_am_pm_under_italian_locale() {
    let session = start("UTC");
    wait_for_zone(&session, "UTC +0000");

    let session = start("Asia/Tokyo");
    wait_for_zone(&session, "JST +0900");
}
