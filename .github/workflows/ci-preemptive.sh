#!/usr/bin/env sh

set -ex

CARGO=cargo
if [ "${CROSS}" = "1" ]; then
    export CARGO_NET_RETRY=5
    export CARGO_NET_TIMEOUT=10

    cargo install cross --git https://github.com/cross-rs/cross --rev c7dee4d008475ce1c140773cbcd6078f4b86c2aa
    CARGO=cross
fi

# If a test crashes, we want to know which one it was.
export RUST_TEST_THREADS=1
export RUST_BACKTRACE=1

# Optional repeat count for every test invocation (default 1): positional
# arg wins over the ROUNDS env var. The loop sits after `cargo clean`, so
# all rounds share one build.
ROUNDS="${1:-${ROUNDS:-1}}"
case "${ROUNDS}" in
    ''|*[!0-9]*) ROUNDS=1 ;;
esac
if [ "${ROUNDS}" -lt 1 ]; then
    ROUNDS=1
fi

run_tests() {
    i=1
    while [ "${i}" -le "${ROUNDS}" ]; do
        echo "=== test round ${i}/${ROUNDS} ==="
        "$@"
        i=$((i + 1))
    done
}

# Doctest binaries run from a temp dir outside target/, so the staged
# open_coroutine_hook dylib is not found via the exe's own directory.
# Put the profile deps dirs on the loader search path.
for d in \
    "${PROJECT_DIR}/target/${TARGET}/debug/deps" \
    "${PROJECT_DIR}/target/${TARGET}/release/deps" \
    "${PROJECT_DIR}/target/debug/deps" \
    "${PROJECT_DIR}/target/release/deps";
     do
    export LD_LIBRARY_PATH="${d}:${LD_LIBRARY_PATH:-}"
    export DYLD_LIBRARY_PATH="${d}:${DYLD_LIBRARY_PATH:-}"
    export PATH="${d}:${PATH}"
done

# test open-coroutine-core mod
cd "${PROJECT_DIR}"/core
"${CARGO}" clean
run_tests "${CARGO}" test --target "${TARGET}" --features preemptive,ci
"${CARGO}" clean
run_tests "${CARGO}" test --target "${TARGET}" --features preemptive,ci --release

# test open-coroutine
cd "${PROJECT_DIR}"/open-coroutine
"${CARGO}" clean
run_tests "${CARGO}" test --target "${TARGET}" --features preemptive,ci
"${CARGO}" clean
run_tests "${CARGO}" test --target "${TARGET}" --features preemptive,ci --release

# test completion_io
if [ "${TARGET}" = "x86_64-unknown-linux-gnu" ] || [ "${OS}" = "windows-latest" ]; then
    cd "${PROJECT_DIR}"/core
    "${CARGO}" clean
    run_tests "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci
    "${CARGO}" clean
    run_tests "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci --release
    cd "${PROJECT_DIR}"/open-coroutine
    "${CARGO}" clean
    run_tests "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci
    "${CARGO}" clean
    run_tests "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci --release
fi
