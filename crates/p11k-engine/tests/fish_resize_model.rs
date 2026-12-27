//! Fish prompt row model: hard-newline segments, indentation, pending wrap and cursor offsets.

mod common;

use std::process::Command;

use common::assert_on_path;
use tempfile::TempDir;

struct ModelCase<'a> {
    name: &'static str,
    buffer: &'a str,
    cursor: usize,
    cols: u16,
    rows: usize,
    pending: bool,
    prefix: usize,
}

fn run_model(case: &ModelCase<'_>, dir: &TempDir) -> (usize, bool, usize) {
    let buffer_path = dir.path().join("buffer");
    std::fs::write(&buffer_path, case.buffer.as_bytes()).expect("write buffer");
    let script_path = dir.path().join("check.fish");
    let script = r#"
function commandline
    if test (count $argv) -eq 0
        cat "$P11K_TEST_BUFFER"
        printf '\n'
        return 0
    end
    if test "$argv[1]" = '-C'
        echo "$P11K_TEST_CURSOR"
        return 0
    end
    return 1
end
source "$P11K_TEST_TEMPLATE"
set -l metrics (_p11k_cursor_metrics $P11K_TEST_COLS ' IN> ')
if test $status -ne 0; or test (count $metrics) -ne 3
    echo "ERR status=$status count="(count $metrics) >&2
    exit 1
end
printf '%s %s %s\n' $metrics[1] $metrics[2] $metrics[3]
"#;
    std::fs::write(&script_path, script).expect("write script");
    let output = Command::new("fish")
        .arg(&script_path)
        .env("HOME", dir.path())
        .env("P11K_ANNOUNCE", dir.path().join("announce"))
        .env("P11K_ACK", dir.path().join("ack"))
        .env(
            "P11K_TEST_TEMPLATE",
            format!("{}/templates/fish/p11k.fish", env!("CARGO_MANIFEST_DIR")),
        )
        .env("P11K_TEST_BUFFER", &buffer_path)
        .env("P11K_TEST_CURSOR", case.cursor.to_string())
        .env("P11K_TEST_COLS", case.cols.to_string())
        .output()
        .expect("run fish model check");
    assert!(
        output.status.success(),
        "{}: fish model check failed: {}",
        case.name,
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).expect("utf-8 output");
    let fields: Vec<&str> = text.split_whitespace().collect();
    assert_eq!(fields.len(), 3, "{}: output {text:?}", case.name);
    (
        fields[0].parse().expect("rows"),
        fields[1] == "1",
        fields[2].parse().expect("prefix"),
    )
}

#[test]
fn fish_cursor_metrics_follow_segment_rows_and_pending_wrap() {
    assert_on_path("fish");
    let dir = tempfile::tempdir().expect("tempdir");
    let long160 = "Z".repeat(160);
    let long260 = "Z".repeat(260);
    let exact_fill = "Z".repeat(75); // left prompt width 5 + 75 = 80 columns
    let one_over = "Z".repeat(76);
    let cases: Vec<ModelCase<'_>> = vec![
        ModelCase {
            name: "empty input",
            buffer: "",
            cursor: 0,
            cols: 20,
            rows: 0,
            pending: false,
            prefix: 5,
        },
        ModelCase {
            name: "160 ASCII at 92 columns",
            buffer: &long160,
            cursor: 160,
            cols: 92,
            rows: 1,
            pending: false,
            prefix: 165,
        },
        ModelCase {
            name: "260 ASCII at 92 columns",
            buffer: &long260,
            cursor: 260,
            cols: 92,
            rows: 2,
            pending: false,
            prefix: 265,
        },
        ModelCase {
            name: "exact fill keeps pending wrap on the first row",
            buffer: &exact_fill,
            cursor: 75,
            cols: 80,
            rows: 0,
            pending: true,
            prefix: 80,
        },
        ModelCase {
            name: "one over the column count wraps once",
            buffer: &one_over,
            cursor: 76,
            cols: 80,
            rows: 1,
            pending: false,
            prefix: 81,
        },
        ModelCase {
            name: "cursor in the middle of a soft wrapped line",
            buffer: &long160,
            cursor: 40,
            cols: 30,
            rows: 1,
            pending: false,
            prefix: 45,
        },
        ModelCase {
            name: "one hard newline with an empty middle segment",
            buffer: "a\n\nb",
            cursor: 4,
            cols: 20,
            rows: 2,
            pending: false,
            prefix: 6,
        },
        ModelCase {
            name: "fish syntax indentation on multiline input",
            buffer: "if true\n  echo hi",
            cursor: 17,
            cols: 80,
            rows: 1,
            pending: false,
            prefix: 18,
        },
        ModelCase {
            name: "multiple hard newlines keep each prior segment",
            buffer: "if true\necho one\necho two",
            cursor: 25,
            cols: 80,
            rows: 2,
            pending: false,
            prefix: 17,
        },
        ModelCase {
            name: "cursor in the middle of a hard newline segment",
            buffer: "abc\ndefgh",
            cursor: 5,
            cols: 20,
            rows: 1,
            pending: false,
            prefix: 6,
        },
        ModelCase {
            name: "wide characters use their terminal cell width",
            buffer: "中a",
            cursor: 2,
            cols: 8,
            rows: 0,
            pending: true,
            prefix: 8,
        },
        ModelCase {
            name: "ANSI escapes are not counted as visible cells",
            buffer: "\x1b[31mab\x1b[0m",
            cursor: 11,
            cols: 7,
            rows: 0,
            pending: true,
            prefix: 7,
        },
    ];
    for case in cases {
        let (rows, pending, prefix) = run_model(&case, &dir);
        assert_eq!(
            (rows, pending, prefix),
            (case.rows, case.pending, case.prefix),
            "{}",
            case.name
        );
    }
}
