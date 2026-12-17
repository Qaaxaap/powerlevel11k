# Prompt protocol

The engine and the shell divide the prompt area into reserved header rows and the input row. The
shell owns the input row and its line editor; the engine owns the header and returns the shape the
shell needs. This document records the ack wire format and the order of the handshake.

## Prompt-ready signal

The shell prints `ESC ] 1337 ; p11k ; p ; <generation> BEL` after the reserved rows and before the
input row. The generation is the prompt request that produced the header. The terminal ignores the
unknown OSC; the engine removes it from the forwarded stream and paints the header only when its
generation matches the pending or most recently acked header.

## Ack

The engine writes the ack atomically to `P11K_ACK`. The format is line-oriented and has seven
lines:

```text
<header rows>
<fold flag>
<input-row present>
<input row left>
<input row right>
<right indent>
<generation>
```

- `header rows` is the number of rows the shell reserves above the input row. It includes blank
  rows and the ruler row.
- `fold flag` is `0` or `1`. It is reserved for transient prompts and is currently always `0`.
- `input-row present` is `1` when `layout.input` exists. When it is `0`, the shell keeps its
  existing prompt and ignores the empty input strings.
- `input row left` and `input row right` are the prompt strings encoded for the target shell by
  the engine encoder. They include shell metacharacter escapes and non-printing markers; the
  shell installs them as prompt text and does not re-escape them. They are empty when
  `layout.input` is absent. The left and right strings must not contain a line break; the engine
  rejects such a value instead of producing a truncated or shifted ack.
- `right indent` is the number of columns kept free to the right of the right column.
- `generation` echoes the generation from the announce request.

The engine writes `ack.tmp` and renames it over `ack`. A failure leaves any previous ack file
untouched. The shell reads the ack after it announces the prompt state and removes it only when
the generation matches its current request. An ack from an older generation stays in place until
the engine overwrites it or the next prompt removes it before announcing. The ack lines themselves
are raw values; only the prompt strings carry shell syntax.

## Announce

The shell increments a per-session generation for each prompt and writes `h<TAB><generation>` to
the `P11K_ANNOUNCE` FIFO. The engine renders the prompt for that generation and writes an ack with
the same generation. The shell ignores an ack whose generation does not match its current request
and keeps waiting; it removes stale ack files before announcing. Unknown request lines are ignored
so a newer shell can add messages without breaking an older engine.

If the ack does not arrive, the shell prints its fallback prompt without the prompt-ready signal.
The engine then does not paint rows the shell did not reserve, even if a late ack arrives after the
timeout. If an ack from an older prompt arrives late, its generation does not match the next
request, and its header is never painted for the wrong prompt.

## Order

```text
shell increments the generation and announces prompt state
→ engine renders header and input row for that generation
→ engine writes the ack with the same generation
→ shell accepts the matching ack and installs the prompt strings
→ shell prints the reserved rows, the prompt-ready signal with the generation and the input row
→ engine paints the header when a matching signal reaches it
```

When `layout.input` is absent, the handshake still reserves the header rows; the ack carries
empty input strings and `frame.last` is ignored.

The initial implementation renders synchronously. Generation matching makes a late ack safe to
discard, but resize repainting and transient folding are still follow-up work; resize currently
clears the pending and last header until the next prompt request.
