# xtask CLI messages. English is the source catalog.

xtask-test-root-prompt = root tests need elevated privileges. Run them with sudo? [y/N]
xtask-test-root-skip-noninteractive = root tests skipped: no usable privilege elevation in a non-interactive environment
xtask-test-root-skip-declined = root tests skipped: elevation declined
xtask-test-root-skip-timeout = root tests skipped: elevation timed out after { $seconds } seconds
xtask-test-root-skip-failed = root tests skipped: cannot elevate: { $error }
xtask-test-root-running = running root tests
xtask-test-root-passed = root tests passed
xtask-test-root-failed = root tests failed with status { $status }
xtask-test-root-compile-failed = cannot build the context_root test executable: { $error }
xtask-test-root-no-executable = cannot locate the context_root test executable
xtask-test-root-refuse-root = refusing to run tests as root; run as a normal user
xtask-test-root-run-failed = root tests could not start: { $error }
xtask-test-root-env-missing = cannot find { $name } for the root test process
