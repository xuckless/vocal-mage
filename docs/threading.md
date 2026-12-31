# Threading and sessions

## Who runs where

- Loading a model reads files and blocks. Do it off your UI thread.
- A model is shared: open as many sessions from it as you need. Sessions keep it alive, so freeing the model is safe.
- Each session runs on its own worker thread with bounded input and output queues. Nothing runs on the thread that
  calls you, and the library never calls into your code: you read events when you want them.

## Calls

| Call | Waits? | Notes |
|---|---|---|
| Push audio or text | No | Input is copied. A full queue takes nothing and returns `WOULD_BLOCK` |
| Finish | No | No more input; the session still sends its remaining events |
| Cancel | No | Drops queued input and unread events, then sends `cancelled` |
| Read the next event | Up to your timeout | If you read slowly, the worker waits. Nothing is lost |
| Free a session | For the worker | Cancels first if it is still running |

Different threads may push, finish, cancel and read one session. Only one may read at a time, and freeing must not
race any other call on that session.

On `WOULD_BLOCK`, read events, then push the same input again.

## States

| State | push | finish | cancel | worker done | worker error |
|---|---|---|---|---|---|
| Open | Open, queues input | Finishing | Cancelling | not possible | Failed |
| Finishing | rejected | nothing | Cancelling | Done | Failed |
| Cancelling | rejected | nothing | nothing | Cancelled | Cancelled |
| Done, Cancelled, Failed | rejected | nothing | nothing | not possible | not possible |

A rejected call returns `INVALID_STATE`. Every session ends with exactly one `done`, `cancelled` or `error` event.

Downloads are sessions too. They take no input, so they start in Finishing.

## Interrupting a reply

When a listening session sends `speech_start`, cancel the speaking session, drop the audio you have not played yet,
and open a new speaking session for the next reply. The model stays loaded.

## Lifetimes in C

An event returned by `vm_next` is borrowed: it is valid until the next `vm_next` or free on that session. Copy what
you keep. `vm_last_error` is per thread and valid until that thread's next `vm_` call. The header
[`vocal_mage.h`](../crates/vocal-mage-ffi/include/vocal_mage.h) documents every pointer.
