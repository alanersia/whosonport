# Architecture

`portui-core` contains UI-independent domain and JSON types. Platform socket providers feed a `NetworkSnapshot`; process resolution enriches only owning PIDs; Docker API rows are reconciled by exact host address, port, and protocol; project attribution runs last.

The CLI runtime is the composition root shared by commands and the TUI. TUI refreshes use one background task at a time. A cancellation flag stops `/proc` traversal, async Docker requests have a three-second timeout, and refresh requests are coalesced rather than overlapped.

Crate dependencies point toward `portui-core`. Ratatui types never enter domain or provider crates. Provider/action traits exist only at OS/Docker boundaries that require cross-platform implementations or deterministic mocks.

