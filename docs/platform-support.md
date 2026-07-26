# Platform support

Linux uses structured `/proc` socket tables and FD symlinks. macOS uses `proc_pidfdinfo` through `netstat2`. Windows uses the extended TCP/UDP tables through `netstat2`. All providers expose TCP, UDP, IPv6, and ownership capabilities independently.

Process metadata is permission-dependent on every platform. Unix supports SIGTERM, SIGINT, and explicit SIGKILL. Windows force termination uses the native mechanism exposed by `sysinfo`; graceful Unix-signal semantics are never claimed on Windows.

Docker uses the local Unix socket on Linux/macOS and Docker Desktop’s named pipe on Windows. Unsupported or unavailable Docker access is nonfatal.

