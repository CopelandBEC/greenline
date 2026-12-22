#!/usr/bin/env bash
# Checks that every place holding the version agrees with Cargo.toml, release notes
# included. CI runs it on every build, so a version bump can't merge half done.
set -euo pipefail

v=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || { echo "::error::Unexpected version '$v' in Cargo.toml"; exit 1; }
num=${v%%-*}
quad="${num//./,},0"

fail=0
check() { tr -d '\r' < "$1" | grep -F -- "$2" > /dev/null || { echo "::error file=$1::The version is $v, but $1 doesn't say: $2"; fail=1; }; }
check greenline.rc "FILEVERSION $quad"
check greenline.rc "PRODUCTVERSION $quad"
check greenline.rc "\"FileVersion\", \"$v\""
check greenline.rc "\"ProductVersion\", \"$v\""
check installer/greenline.iss "#define AppVersion \"$v\""
check installer/greenline.iss "#define AppNumVersion \"$num\""
check docs/release-notes.md "Greenline-$v-setup.exe"
[[ $fail == 0 ]] && echo "Version $v everywhere."
exit $fail
