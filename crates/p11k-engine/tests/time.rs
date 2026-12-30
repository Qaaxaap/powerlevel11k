//! End-to-end time segment tests under a non-English LC_TIME and non-local time zones.

mod common;

use std::time::{Duration, Instant};

use common::*;

const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "T[" }, { segment = "time" }, { text = "]" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.time.behavior]
format = "%a %b %Z %z %p"
"#;

const REALTIME_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "H[" }, { segment = "time" }, { text = "]" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "IN>" }]]
right = []

[segments.time.behavior]
format = "%s"
"#;

const INPUT_ROW_ONLY_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I[" }, { segment = "time" }, { text = "]" }]]
right = []

[segments.time.behavior]
format = "%s"
"#;

const MIXED_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "H[" }, { segment = "time" }, { text = "]" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I[" }, { segment = "time" }, { text = "]" }]]
right = []

[segments.time.behavior]
format = "%s"
"#;

fn locale_available(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase().replace('-', "");
    let output = std::process::Command::new("locale")
        .arg("-a")
        .output()
        .expect("the devShell provides the locale tool");
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .any(|entry| entry.to_ascii_lowercase().replace('-', "") == normalized)
}

fn is_cjk(character: char) -> bool {
    ('\u{3400}'..='\u{4dbf}').contains(&character)
        || ('\u{4e00}'..='\u{9fff}').contains(&character)
        || ('\u{f900}'..='\u{faff}').contains(&character)
}

fn start(tz: &str) -> Session {
    Session::start_with_config_and_env("zsh", CONFIG, &format!("TZ={tz} LC_TIME=zh_CN.UTF-8"))
}

fn start_with(config: &str, tz: &str) -> Session {
    Session::start_with_config_env_and_size(
        "zsh",
        config,
        &format!("TZ={tz} LC_TIME=zh_CN.UTF-8"),
        80,
        12,
    )
}

fn wait_for_zone(session: &Session, zone: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        let line = screen
            .lines()
            .rev()
            .find(|line| line.trim_start().starts_with("T["));
        line.is_some_and(|line| line.contains(zone))
    });
    let line = screen
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("T["))
        .expect("time header");
    assert!(
        line.contains(zone),
        "the last time header does not contain {zone:?}; screen: {screen:?}"
    );
    let words: Vec<&str> = line.split_whitespace().collect();
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    assert!(
        words.iter().any(|word| months.contains(word)),
        "the month name must stay English under LC_TIME=zh_CN.UTF-8; screen: {screen:?}"
    );
    assert!(
        words.iter().any(|word| weekdays.contains(word)),
        "the weekday must stay English under LC_TIME=zh_CN.UTF-8; screen: {screen:?}"
    );
    assert!(
        words.iter().any(|word| *word == "AM" || *word == "PM"),
        "AM/PM must stay English under LC_TIME=zh_CN.UTF-8; screen: {screen:?}"
    );
    assert!(
        !line.chars().any(is_cjk),
        "the time header must not use Chinese words from LC_TIME; screen: {screen:?}"
    );
    screen
}

fn header_epoch(screen: &str) -> Option<u64> {
    let line = screen
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("H["))?;
    let body = line.split("H[").nth(1)?;
    let digits: String = body
        .chars()
        .skip_while(|character| !character.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn input_epoch(screen: &str) -> Option<u64> {
    let line = screen
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("I["))?;
    let body = line.split("I[").nth(1)?;
    let digits: String = body
        .chars()
        .skip_while(|character| !character.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn flat(screen: &str) -> String {
    screen
        .chars()
        .filter(|&character| character != '\n' && character != '\r')
        .collect()
}

fn input_chars(count: usize) -> String {
    "BEFJMRUVXZ".chars().cycle().take(count).collect()
}

fn wait_for_input(session: &Session, input: &str, prefix: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        flat(screen).contains(input)
            && screen
                .lines()
                .any(|line| line.trim_start().starts_with(prefix))
    });
    assert!(
        flat(&screen).contains(input)
            && screen
                .lines()
                .any(|line| line.trim_start().starts_with(prefix)),
        "the input did not render completely; screen: {screen:?}"
    );
    screen
}

fn wait_for_epoch(session: &Session, expected: Option<u64>) -> u64 {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        let epoch = header_epoch(screen);
        epoch.is_some() && (expected.is_none() || epoch == expected)
    });
    header_epoch(&screen).unwrap_or_else(|| panic!("time header epoch missing; screen: {screen:?}"))
}

fn observe_header_epoch_unchanged(session: &Session, expected: u64, window: Duration) {
    let deadline = Instant::now() + window;
    loop {
        let screen = session.screen();
        assert_eq!(
            header_epoch(&screen),
            Some(expected),
            "the header epoch changed during the observation window; screen: {screen:?}"
        );
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn observe_input_epoch_unchanged(session: &Session, expected: u64, window: Duration) {
    let deadline = Instant::now() + window;
    loop {
        let screen = session.screen();
        assert_eq!(
            input_epoch(&screen),
            Some(expected),
            "the input-row epoch changed during the observation window; screen: {screen:?}"
        );
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn renders_in_the_requested_zone_with_english_names_under_chinese_locale() {
    assert!(
        locale_available("zh_CN.UTF-8"),
        "the devShell locale archive must provide zh_CN.UTF-8"
    );

    let session = start("UTC");
    wait_for_zone(&session, "UTC +0000");

    let session = start("Asia/Tokyo");
    wait_for_zone(&session, "JST +0900");
}

#[test]
fn shell_tz_change_applies_to_the_next_prompt() {
    assert!(
        locale_available("zh_CN.UTF-8"),
        "the devShell locale archive must provide zh_CN.UTF-8"
    );

    let session = start("UTC");
    wait_for_zone(&session, "UTC +0000");

    session.send("export TZ=Asia/Tokyo");
    wait_for_zone(&session, "JST +0900");

    session.send("export TZ=UTC");
    wait_for_zone(&session, "UTC +0000");
}

#[test]
fn realtime_header_updates_every_second_without_touching_wrapped_input() {
    let session = start_with(REALTIME_CONFIG, "UTC");
    let input = input_chars(100);
    session.send_text(&input);
    wait_for_input(&session, &input, "IN>");
    let first = wait_for_epoch(&session, None);

    let screen = session.wait_until(Duration::from_secs(4), |screen| {
        header_epoch(screen).is_some_and(|epoch| epoch != first)
    });
    let second = header_epoch(&screen).expect("updated time header");
    assert!(
        second > first,
        "the realtime header did not advance: {first} -> {second}; screen: {screen:?}"
    );
    let screen = session.wait_until(Duration::from_secs(4), |screen| {
        header_epoch(screen).is_some_and(|epoch| epoch > second)
    });
    let third = header_epoch(&screen).expect("second updated time header");
    assert!(
        third > second,
        "the realtime header did not advance a second time: {second} -> {third}; screen: {screen:?}"
    );
    assert!(
        flat(&screen).contains(&input),
        "the realtime header refresh changed the wrapped input; screen: {screen:?}"
    );
    assert_eq!(
        screen.lines().filter(|line| line.contains("H[")).count(),
        1,
        "the realtime header refresh duplicated the header; screen: {screen:?}"
    );
}

#[test]
fn realtime_can_be_disabled_and_input_row_time_never_ticks() {
    let disabled = REALTIME_CONFIG.replace("format = \"%s\"", "format = \"%s\"\nrealtime = false");
    let session = start_with(&disabled, "UTC");
    let first = wait_for_epoch(&session, None);
    observe_header_epoch_unchanged(&session, first, Duration::from_millis(2200));
    session.send("true");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_epoch(screen).is_some_and(|epoch| epoch > first)
    });
    assert!(
        header_epoch(&screen).is_some_and(|epoch| epoch > first),
        "realtime = false must still render a fresh time on the next prompt; screen: {screen:?}"
    );

    let input_only = start_with(INPUT_ROW_ONLY_CONFIG, "UTC");
    let screen = input_only.wait_until(Duration::from_secs(10), |screen| {
        input_epoch(screen).is_some()
    });
    let first = input_epoch(&screen).expect("input-row time");
    observe_input_epoch_unchanged(&input_only, first, Duration::from_millis(2200));

    let mixed = start_with(MIXED_CONFIG, "UTC");
    let screen = mixed.wait_until(Duration::from_secs(10), |screen| {
        header_epoch(screen).is_some() && input_epoch(screen).is_some()
    });
    let header = header_epoch(&screen).expect("mixed header epoch");
    let input = input_epoch(&screen).expect("mixed input epoch");
    let screen = mixed.wait_until(Duration::from_secs(4), |screen| {
        header_epoch(screen).is_some_and(|epoch| epoch != header)
    });
    assert_ne!(header_epoch(&screen), Some(header));
    assert_eq!(
        input_epoch(&screen),
        Some(input),
        "the header updates while the input-row time stays at its prompt-time value; screen: {screen:?}"
    );
}

#[test]
fn shell_tz_change_and_unexported_tz_follow_the_prompt_environment() {
    assert!(
        locale_available("zh_CN.UTF-8"),
        "the devShell locale archive must provide zh_CN.UTF-8"
    );
    let local = jiff::tz::TimeZone::try_system_with_tz_env(None).expect("system local time zone");
    let local_label =
        jiff::fmt::strtime::format("%Z %z", &jiff::Timestamp::now().to_zoned_datetime(local))
            .expect("format local zone");
    let local_is_utc = local_label == "UTC +0000";
    let start_tz = if local_is_utc { "Asia/Tokyo" } else { "UTC" };
    let start_label = if local_is_utc {
        "JST +0900"
    } else {
        "UTC +0000"
    };
    let unexported_tz = if local_label == "JST +0900" {
        "UTC"
    } else {
        "Asia/Tokyo"
    };

    let session = start(start_tz);
    wait_for_zone(&session, start_label);
    session.send("export TZ=Not/AZone");
    wait_for_zone(&session, &local_label);

    let session = start(start_tz);
    wait_for_zone(&session, start_label);
    session.send(&format!("unset TZ; TZ={unexported_tz}"));
    wait_for_zone(&session, &local_label);
}

#[test]
fn realtime_stops_while_a_command_runs_and_restarts_on_the_next_prompt() {
    let session = start_with(REALTIME_CONFIG, "UTC");
    let _first = wait_for_epoch(&session, None);
    session.send("printf 'P11K%s\\n' CMDSTART; sleep 4");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        flat(screen).contains("P11KCMDSTART")
    });
    let running_epoch = header_epoch(&screen).expect("header while the command runs");

    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut seen_header = false;
    loop {
        let screen = session.screen();
        if let Some(epoch) = header_epoch(&screen) {
            seen_header = true;
            assert_eq!(
                epoch, running_epoch,
                "the realtime timer must not repaint while a command runs; screen: {screen:?}"
            );
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        seen_header,
        "the header was not visible while the command ran; screen: {:?}",
        session.screen()
    );

    session.cancel_line();
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_epoch(screen).is_some_and(|epoch| epoch > running_epoch)
    });
    let next_prompt_epoch = header_epoch(&screen)
        .filter(|epoch| *epoch > running_epoch)
        .expect("new prompt epoch after Ctrl-C");
    let screen = session.wait_until(Duration::from_secs(5), |screen| {
        header_epoch(screen).is_some_and(|epoch| epoch > next_prompt_epoch)
    });
    assert!(
        header_epoch(&screen).is_some_and(|epoch| epoch > next_prompt_epoch),
        "the realtime timer did not restart after Ctrl-C; screen: {screen:?}"
    );
}
