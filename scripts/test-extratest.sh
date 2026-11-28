#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/sccache-cargo-test.XXXXXX")
trap 'rm -rf "$tmp"' 0
trap 'exit 1' 1 2 3 15
cat > "$tmp/fake cargo" <<'EOF'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$TRACE"
EOF
chmod 700 "$tmp/fake cargo"
export TRACE="$tmp/trace"
export CARGO="$tmp/fake cargo"
sh "$root/scripts/extratest.sh" checkall
[ "$(wc -l < "$TRACE" | tr -d ' ')" = 12 ]
[ "$(sort -u "$TRACE" | wc -l | tr -d ' ')" = 12 ]
[ "$(grep -c -- '--locked' "$TRACE")" = 12 ]
[ "$(grep -c -- '--target x86_64-unknown-linux-gnu' "$TRACE")" = 9 ]
[ "$(grep -c -- '--target x86_64-pc-windows-gnu' "$TRACE")" = 3 ]
grep -Fx 'check --locked --target x86_64-unknown-linux-gnu --all-targets --no-default-features' "$TRACE"
if grep -E 'windows-gnu.*dist-(server|tests)' "$TRACE"; then
    printf '%s\n' 'error: Windows received unsupported distribution server features' >&2
    exit 1
fi
: > "$TRACE"
sh "$root/scripts/extratest.sh" test
grep -Fx 'test --locked --target x86_64-unknown-linux-gnu --no-default-features --features all,dist-tests -- --test-threads 1 test_dist_nobuilder' "$TRACE"
: > "$TRACE"
if sh "$root/scripts/extratest.sh"; then
    printf '%s\n' 'error: missing mode was accepted' >&2
    exit 1
fi
[ ! -s "$TRACE" ]
printf '%s\n' 'Cargo command routing verified'
