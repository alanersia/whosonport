# Permissions

portui starts without elevated privileges. Socket rows survive missing PID or process metadata, and the UI reports partial capability.

It never invokes `sudo`, requests a password, or automatically relaunches. When deliberately run elevated, avoid inherited untrusted Docker/config environment variables, do not open URLs, and use a config path owned by the intended user. Local endpoint validation prevents an elevated process from following a remote Docker endpoint.

Permission failures during termination identify the PID and suggest using the process owner or an administrator-controlled workflow; portui does not escalate.

