package vocalmage

/*
#include "vocal_mage.h"
*/
import "C"

import (
	"context"
	"io"
	"iter"
	"slices"
	"unsafe"
)

// Event is one of the concrete types below.
type Event interface{ event() }

// Word is a recognised word. Times are seconds from the start of the session.
type Word struct {
	Text       string
	Start, End float32
	Join       bool // written without a space before it
}

// SpeechStart says someone began talking.
type SpeechStart struct{ Time float32 }

// Partial holds words that may still change; it replaces the previous Partial.
type Partial struct{ Words []Word }

// Commit holds final words.
type Commit struct{ Words []Word }

// EndOfTurn says the speaker finished. Probability is -1 when the model gives none.
type EndOfTurn struct{ Time, Probability float32 }

// Audio is mono speech.
type Audio struct {
	Samples    []float32
	SampleRate int
}

// Text is the next piece of cleaned text.
type Text struct{ Text string }

// Progress counts a download.
type Progress struct{ BytesDone, BytesTotal uint64 }

// Done, Cancelled and Failed end a session; exactly one of them arrives.
type Done struct{}

// Cancelled ends a cancelled session.
type Cancelled struct{}

// Failed ends a session that hit an error.
type Failed struct{ Err *Error }

func (SpeechStart) event() {}
func (Partial) event()     {}
func (Commit) event()      {}
func (EndOfTurn) event()   {}
func (Audio) event()       {}
func (Text) event()        {}
func (Progress) event()    {}
func (Done) event()        {}
func (Cancelled) event()   {}
func (Failed) event()      {}

func words(e *C.vm_event) []Word {
	var out []Word
	for _, w := range unsafe.Slice(e.words, e.words_len) {
		out = append(out, Word{C.GoString(w.text), float32(w.start), float32(w.end), w.join != 0})
	}
	return out
}

// Everything is copied: the C event is only borrowed.
var events = map[C.vm_event_type]func(*C.vm_event) Event{
	C.VM_EVENT_SPEECH_START: func(e *C.vm_event) Event { return SpeechStart{float32(e.time)} },
	C.VM_EVENT_PARTIAL:      func(e *C.vm_event) Event { return Partial{words(e)} },
	C.VM_EVENT_COMMIT:       func(e *C.vm_event) Event { return Commit{words(e)} },
	C.VM_EVENT_END_OF_TURN: func(e *C.vm_event) Event {
		return EndOfTurn{float32(e.time), float32(e.probability)}
	},
	C.VM_EVENT_AUDIO: func(e *C.vm_event) Event {
		samples := unsafe.Slice((*float32)(unsafe.Pointer(e.samples)), e.samples_len)
		return Audio{slices.Clone(samples), int(e.sample_rate)}
	},
	C.VM_EVENT_TEXT: func(e *C.vm_event) Event { return Text{C.GoString(e.text)} },
	C.VM_EVENT_PROGRESS: func(e *C.vm_event) Event {
		return Progress{uint64(e.bytes_done), uint64(e.bytes_total)}
	},
	C.VM_EVENT_DONE:      func(*C.vm_event) Event { return Done{} },
	C.VM_EVENT_CANCELLED: func(*C.vm_event) Event { return Cancelled{} },
	C.VM_EVENT_ERROR: func(e *C.vm_event) Event {
		return Failed{newError(e.code, C.GoString(e.text))}
	},
}

// How long one wait inside the library lasts: the delay before Next sees a cancelled context or a Close.
const sliceMillis = 20

// Session is one listening stretch, spoken reply or cleanup. It is safe for concurrent use.
type Session struct {
	h       *handle
	reading chan struct{} // held by the one goroutine inside vm_next
}

func newSession(ptr *C.vm_session) *Session {
	free := func(p unsafe.Pointer) { C.vm_session_free((*C.vm_session)(p)) }
	return &Session{newHandle(unsafe.Pointer(ptr), free), make(chan struct{}, 1)}
}

func (s *Session) use(call func(*C.vm_session) C.vm_status) error {
	return s.h.use(func(p unsafe.Pointer) C.vm_status { return call((*C.vm_session)(p)) })
}

// PushFloat32 queues a copy of mono audio in [-1, 1]. ErrWouldBlock means nothing was taken: read events, push again.
func (s *Session) PushFloat32(pcm []float32) error {
	return s.use(func(p *C.vm_session) C.vm_status {
		return C.vm_push_f32(p, (*C.float)(unsafe.SliceData(pcm)), C.size_t(len(pcm)))
	})
}

// PushInt16 is PushFloat32 for 16-bit audio.
func (s *Session) PushInt16(pcm []int16) error {
	return s.use(func(p *C.vm_session) C.vm_status {
		return C.vm_push_i16(p, (*C.int16_t)(unsafe.SliceData(pcm)), C.size_t(len(pcm)))
	})
}

// PushText queues a copy of the next piece of text.
func (s *Session) PushText(text string) error {
	return s.use(func(p *C.vm_session) C.vm_status {
		return C.vm_push_text(p, (*C.char)(unsafe.Pointer(unsafe.StringData(text))), C.size_t(len(text)))
	})
}

// Finish says no more input is coming.
func (s *Session) Finish() error {
	return s.use(func(p *C.vm_session) C.vm_status { return C.vm_finish(p) })
}

// Cancel discards queued input and unread events.
func (s *Session) Cancel() error {
	return s.use(func(p *C.vm_session) C.vm_status { return C.vm_cancel(p) })
}

// Close cancels the session if it is still running and frees it. Closing again does nothing.
func (s *Session) Close() error {
	s.h.close()
	return nil
}

// Next waits for the next event. It returns io.EOF once the final event has been read.
func (s *Session) Next(ctx context.Context) (Event, error) {
	select {
	case s.reading <- struct{}{}:
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	defer func() { <-s.reading }()
	for {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		var status C.vm_status
		var event Event
		// The event is copied while the lock still keeps the session alive.
		err := s.use(func(p *C.vm_session) C.vm_status {
			var raw *C.vm_event
			status = C.vm_next(p, sliceMillis, &raw)
			if status == C.VM_OK {
				if convert := events[raw._type]; convert != nil {
					event = convert(raw)
				}
			}
			return status
		})
		switch {
		case err != nil:
			return nil, err
		case status == C.VM_END:
			return nil, io.EOF
		case event != nil:
			return event, nil
		}
	}
}

// Events yields every event until the session ends. An error is yielded last.
func (s *Session) Events(ctx context.Context) iter.Seq2[Event, error] {
	return func(yield func(Event, error) bool) {
		for {
			event, err := s.Next(ctx)
			if err == io.EOF || !yield(event, err) || err != nil {
				return
			}
		}
	}
}
