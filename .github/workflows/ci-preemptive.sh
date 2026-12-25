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
"${CARGO}" test --target "${TARGET}" --features preemptive,ci
"${CARGO}" clean
"${CARGO}" test --target "${TARGET}" --features preemptive,ci --release

# test open-coroutine
cd "${PROJECT_DIR}"/open-coroutine
"${CARGO}" clean
"${CARGO}" test --target "${TARGET}" --features preemptive,ci
"${CARGO}" clean
"${CARGO}" test --target "${TARGET}" --features preemptive,ci --release

# test completion_io on linux
if [ "${TARGET}" = "x86_64-unknown-linux-gnu" ]; then
    cd "${PROJECT_DIR}"/core
    "${CARGO}" clean
    "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci
    "${CARGO}" clean
    "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci --release
    cd "${PROJECT_DIR}"/open-coroutine
    "${CARGO}" clean
    "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci
    "${CARGO}" clean
    "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci --release
fi

# test completion_io on windows
if [ "${OS}" = "windows-latest" ]; then
    cd "${PROJECT_DIR}"/core
    "${CARGO}" clean
    "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci
    "${CARGO}" clean
    "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci --release
    cd "${PROJECT_DIR}"/open-coroutine
    "${CARGO}" clean
    "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci
    "${CARGO}" clean
    "${CARGO}" test --target "${TARGET}" --no-default-features --features completion_io,preemptive,ci --release
fi
