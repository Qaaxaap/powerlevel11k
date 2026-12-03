engine-not-a-terminal = stdout 不是终端，p11k 必须在终端中运行
engine-terminal-degraded = 终端类型“{ $term }”没有可用的 terminfo 条目，提示符可能无法正确重绘
log-init-failed = 无法打开日志文件：{ $error }
log-invalid-level = 未知的日志等级“{ $level }”，将使用 info 等级记录日志
log-write-failed = 无法写入日志文件：{ $error }
shell-unsupported = “{ $shell }”不属于 zsh、bash、fish 或 pwsh。将在不绘制 p11k 样式的情况下启动“{ $program }”
shell-not-found = “{ $shell }”不在 PATH 中
