# Logging

`open-coroutine` ships a process-wide logger that installs itself as the
[`log`] crate logger. Framework code and applications use the standard `log`
macros (`trace!`, `debug!`, `info!`, `warn!`, `error!`), which
`open_coroutine_core` re-exports, so both share one sink. Only `fatal!` is an
addition: the `log` crate has no fatal level.

If the application installed its own `log` logger before the framework starts,
that logger is left in place and the framework's records go through it.

The whole module is behind the `log` feature. Without it the `log` crate is not
compiled and the macros expand to nothing.

## Design

- Producers format into a thread-local buffer and append to one shared buffer
  under a short mutex.
- A dedicated `open-coroutine-log` thread swaps the buffer out every
  `flush_interval` (128 ms by default) and writes it with the original
  `write`/`WriteFile` entry points, never the hooked ones.
- One file per prefix (`<prefix>.log`), size or daily rotation into
  `<prefix>_<timestamp>.log`, a `<prefix>.log.list` ledger, and a
  `<prefix>.fatal` file for `fatal!`.
- The logger is started by `EventLoops::init` inside the hook DLL, so there
  is exactly one writer per process.

## Configuration

```rust,no_run
use open_coroutine_core::common::log::{Level, LogConfig};

let mut config = LogConfig::default();
config.level = Level::Warn;
config.dir = "logs".into();
config.console = true;
open_coroutine_core::common::log::init(config).expect("init log failed");
```

Calling `set_config` before `init` lets `EventLoops::init` start with that
configuration; after startup only the level can be changed. `console` is
enabled by default, mirroring records to stderr alongside the log file.

## Fatal, panic and crash

`fatal!` stops the writer, writes the record to the active file, the console
(when enabled) and `<prefix>.fatal`, then aborts. The panic hook appends the
panic message and a captured backtrace through the same sink and then chains
to the previously installed hook.

On unix the logger also installs `SIGSEGV`/`SIGBUS`/`SIGFPE`/`SIGILL`/
`SIGABRT` handlers. A handler is async-signal-safe: it appends a fixed message
to `<prefix>.fatal` and stderr through the original syscalls and re-raises the
signal with the default disposition, so the process still terminates normally.
A crash after `fatal!` does not repeat the record.

[`log`]: https://docs.rs/log
