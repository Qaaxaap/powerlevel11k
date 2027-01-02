#!/bin/sh
# Regression cases for classify-changes.sh.
set -eu

script=$(dirname "$0")/classify-changes.sh

expect() {
    expected=$1
    actual=$(printf '%s\n' "$2" | "$script")
    if [ "$actual" != "code=$expected" ]; then
        echo "classify-changes: '$2': expected code=$expected, got $actual" >&2
        exit 1
    fi
}

expect false "README.md"
expect false "docs/design/config.md"
expect false "CONTRIBUTING.zh.md"
expect false ".github/pull_request_template.md"
expect true "docs/reference/config.schema.json"
expect true "crates/p11k-engine/src/app.rs"
expect true "tools/ci/classify-changes.sh"
expect true "README.md
docs/reference/config.schema.json"
expect false "README.md
docs/design/config.md"
