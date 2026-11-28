#!/bin/sh
set -eu

# CARGO is a single executable, not a shell command string.
CARGO=${CARGO:-cargo}
gnutarget=x86_64-unknown-linux-gnu
wintarget=x86_64-pc-windows-gnu

check_features()
{
    if [ -n "$1" ]; then
        "$CARGO" check --locked --target "$target" --all-targets \
            --no-default-features --features "$1"
    else
        "$CARGO" check --locked --target "$target" --all-targets \
            --no-default-features
    fi
}

case "${1:-}" in
    checkall)
        unset OPENSSL_DIR
        export OPENSSL_STATIC=1
        target=$gnutarget
        # "all" already contains dist-client; dist-tests implies both
        # client and server. Keep each distinct feature graph once.
        for features in '' dist-client dist-server 'dist-client,dist-server' \
            dist-tests all 'all,dist-server' 'all,dist-tests'; do
            check_features "$features"
        done
        # Also test the actual manifest default, independently of "all".
        "$CARGO" check --locked --target "$target" --all-targets

        # The distribution server is not supported on Windows.
        export OPENSSL_DIR="$(pwd)/openssl-win"
        target=$wintarget
        check_features ''
        check_features dist-client
        "$CARGO" check --locked --target "$target" --all-targets
        ;;
    test)
        unset OPENSSL_DIR
        export OPENSSL_STATIC=1
        target=$gnutarget
        for tool in docker icecc-create-env; do
            if ! command -v "$tool" >/dev/null 2>&1; then
                printf 'warning: %s is unavailable; distribution tests may fail\n' "$tool" >&2
            fi
        done
        # Integration tests share a server and must run sequentially.
        RUST_BACKTRACE=1 "$CARGO" test --locked --target "$target" \
            --no-default-features --features 'all,dist-tests' \
            -- --test-threads 1 test_dist_nobuilder
        ;;
    *)
        printf 'usage: %s checkall|test\n' "$0" >&2
        exit 2
        ;;
esac
