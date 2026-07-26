# Safety

All destructive actions require a confirmation in the TUI. CLI actions prompt when interactive and require `--yes` otherwise; force kill additionally requires `--force`.

Before signaling, portui re-reads the process and compares PID, start time, and executable identity. It refuses PID 1, itself, its terminal/shell ancestry, and protected system/session names unless the CLI-only `--allow-protected` override is supplied. Name matching is an additional guard, not the identity check.

Docker stop re-inspects the full container ID and running state. Signal delivery and stop requests are not treated as proof of exit; process actions poll for a bounded period and every successful TUI action triggers a fresh socket snapshot.

Untrusted process names, commands, container labels, and project labels have control characters removed. Secret flags and environment-style arguments are redacted before display, JSON serialization, or logging.
