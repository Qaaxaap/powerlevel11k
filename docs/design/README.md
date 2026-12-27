# Design documents

- [Header rendering](header.md): why the engine draws the header, how the shell and the engine cooperate, and the compatibility survey behind the design.
- [Shell startup](shell-startup.md): where each shell loads the engine template, login mode, and the limits of each shell's startup files.
- [Configuration](config.md): the TOML style model, file discovery rules and validation policy.
- [Prompt protocol](protocol.md): the prompt-ready signal, ack wire format and the handshake order.
- [Segment catalogue](segments.md): the target segment set, p10k mapping, refresh behavior, platforms and data sources.
- [Maintenance note](notes/README.md): maintenance, design and implementation notes.
- [Resize repaint note](notes/2026-12-18-resize-repaint.md): the resize repaint decisions, implementation notes and known limits (Chinese).
- [Wrapped-input refresh note](notes/2026-12-27-deferred-wrapped-input-refresh.md): why wrapped-input header refresh is deferred and what remains known (Chinese).
