# Threading and sessions

## Who runs where

- Loading a model reads files and blocks. Do it off your UI thread. It never downloads.
- A model is shared: open as many sessions from it as you need. Sessions keep it alive, so freeing the model is safe.
- The one-call functions, transcribe and synthesize, block until done and run on the thread that calls them. Language
  detection blocks too. Keep them off your UI thread. The Node and browser packages do that for you and return a
  promise.
- Each session runs on its own worker thread with bounded input and output queues. The core never calls into your code:
  you read events when you want them.

## Threads

You give a thread count when you load a model. There is no default.

- All speaking models in a process share one set of threads, fixed by the first one loaded. A model that asks for a
  different number is refused with an error.
- The browser package runs each model on exactly one thread.
- The math runtimes have developer switches in environment variables (`XN_`, `CANDLE_`, `RAYON_NUM_THREADS`). See
  [the promise](../README.md#the-promise).
- A loaded model keeps a voice prepared after its first use.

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

Leaving an event loop neither cancels nor closes a session. You cancel or close it.

## States

| State | push | finish | cancel | worker done | worker error |
|---|---|---|---|---|---|
| Open | Open, queues input | Finishing | Cancelling | not possible | Failed |
| Finishing | rejected | nothing | Cancelling | Done | Failed |
| Cancelling | rejected | nothing | nothing | Cancelled | Cancelled |
| Done, Cancelled, Failed | rejected | nothing | nothing | not possible | not possible |

A rejected call returns `INVALID_STATE`. Every session ends with exactly one `done`, `cancelled` or `error` event. In
C and Rust you read `error` as an event; in the other wrappers the iterator throws or returns it. Warnings are
`warning` events and do not end the session.

Downloads are sessions too. They take no input, so they start in Finishing.

## Interrupting a reply

When a listening session sends `speech_start`, cancel the speaking session, drop the audio you have not played yet,
and open a new speaking session for the next reply. The model stays loaded.

## Lifetimes in C

An event returned by `vm_next` is borrowed: it is valid until the next `vm_next` or free on that session. Copy what
you keep. A `vm_result` is yours until `vm_result_free`. Errors are written into the `vm_error` you pass, so there is
no per-thread error state. The header
[`vocal_mage.h`](../crates/vocal-mage-ffi/include/vocal_mage.h) documents every pointer.
