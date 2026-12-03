engine-not-a-terminal = stdout is not a terminal: p11k must run inside one
engine-terminal-degraded = terminal type "{ $term }" has no usable terminfo entry: the prompt may not redraw correctly
log-init-failed = cannot open the log: { $error }
log-invalid-level = unknown log level "{ $level }": using info
log-write-failed = cannot write the log: { $error }
shell-unsupported = shell "{ $shell }" is not one of zsh, bash, fish or pwsh: starting { $program } without the p11k prompt
shell-not-found = shell "{ $shell }" is not on PATH
