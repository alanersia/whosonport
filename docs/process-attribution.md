# Process and container attribution

Socket ownership is confirmed only when the OS maps a socket identifier to a PID. Process metadata is cached for five seconds and keyed by PID/start identity.

Docker-published bindings are confirmed by Engine API host-side mappings. Exact matching host rows are replaced to avoid duplicate proxy entries. Host-network containers receive strong inference only when their inspected host PID owns the socket. Port numbers and container names alone are never attribution evidence.

Project precedence is Compose project label, Compose working directory, deepest registered root matching the process working directory, bounded Git root, registered executable root, then inference. Project attribution never uses a port number.

