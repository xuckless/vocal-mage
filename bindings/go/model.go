package vocalmage

/*
#include "vocal_mage.h"
*/
import "C"

import (
	"context"
	"unsafe"
)

// LoadOptions says where a model's files come from.
type LoadOptions struct {
	// Dir is the folder holding the model's files. When set, the network is never used.
	Dir string
	// CacheDir is where missing files are downloaded to when Dir is empty; empty means the per-user default.
	CacheDir string
	// OnProgress, if set, is called during a download.
	OnProgress func(Progress)
}

// Model is a loaded model, shared by any number of sessions.
type Model struct{ h *handle }

// LoadModel loads a model from opts.Dir, or downloads what is missing first when Dir is empty.
// Cancelling ctx stops a download; reading the files into memory cannot be interrupted.
func LoadModel(ctx context.Context, id string, opts LoadOptions) (*Model, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	dir := opts.Dir
	if dir == "" {
		var err error
		if dir, err = fetch(ctx, id, opts); err != nil {
			return nil, err
		}
	}
	var a arena
	defer a.free()
	config := C.vm_model_config{id: a.string(id), dir: a.string(dir)}
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	var out *C.vm_model
	if err := check(func() C.vm_status { return C.vm_model_load(&config, &out) }); err != nil {
		return nil, err
	}
	free := func(p unsafe.Pointer) { C.vm_model_free((*C.vm_model)(p)) }
	return &Model{newHandle(unsafe.Pointer(out), free)}, nil
}

// fetch downloads what is missing and returns the model's folder.
func fetch(ctx context.Context, id string, opts LoadOptions) (string, error) {
	var a arena
	defer a.free()
	config := C.vm_fetch_config{id: a.string(id), cache_dir: a.optional(opts.CacheDir)}
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	var out *C.vm_session
	if err := check(func() C.vm_status { return C.vm_fetch_new(&config, &out) }); err != nil {
		return "", err
	}
	session := newSession(out)
	defer session.Close()
	for event, err := range session.Events(ctx) {
		if err != nil {
			return "", err
		}
		switch e := event.(type) {
		case Progress:
			if opts.OnProgress != nil {
				opts.OnProgress(e)
			}
		case Failed:
			return "", e.Err
		}
	}
	path := make([]C.char, 32<<10) // the longest path of any platform
	var length C.size_t
	err := check(func() C.vm_status { return C.vm_fetch_dir(&config, &path[0], C.size_t(len(path)), &length) })
	if err != nil {
		return "", err
	}
	return C.GoStringN(&path[0], C.int(length)), nil
}

// Close frees the model. Sessions already open keep working.
func (m *Model) Close() error {
	m.h.close()
	return nil
}

// ListenOptions configures a speech-to-text session.
type ListenOptions struct {
	Language   string
	SampleRate int      // of the audio you push
	Context    []string // names and terms to favour
}

// SpeakOptions configures a text-to-speech session.
type SpeakOptions struct {
	Language string
	Voice    string // a Voice.ID; empty means the model's first
}

// CleanOptions configures a text cleanup session.
type CleanOptions struct {
	Language string
}

func (m *Model) open(create func(*C.vm_model, **C.vm_session) C.vm_status) (*Session, error) {
	var out *C.vm_session
	err := m.h.use(func(p unsafe.Pointer) C.vm_status { return create((*C.vm_model)(p), &out) })
	if err != nil {
		return nil, err
	}
	return newSession(out), nil
}

// Listen opens a session that takes audio and gives words.
func (m *Model) Listen(opts ListenOptions) (*Session, error) {
	if opts.SampleRate < 0 {
		return nil, &Error{CodeInvalidArgument, "SampleRate is negative"}
	}
	var a arena
	defer a.free()
	config := C.vm_stt_config{language: a.string(opts.Language), sample_rate: C.uint32_t(opts.SampleRate)}
	config.context, config.context_len = a.strings(opts.Context)
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	return m.open(func(model *C.vm_model, out **C.vm_session) C.vm_status {
		return C.vm_stt_new(model, &config, out)
	})
}

// Speak opens a session that takes text and gives audio.
func (m *Model) Speak(opts SpeakOptions) (*Session, error) {
	var a arena
	defer a.free()
	config := C.vm_tts_config{language: a.string(opts.Language), voice: a.optional(opts.Voice)}
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	return m.open(func(model *C.vm_model, out **C.vm_session) C.vm_status {
		return C.vm_tts_new(model, &config, out)
	})
}

// Clean opens a session that takes text and gives cleaned text.
func (m *Model) Clean(opts CleanOptions) (*Session, error) {
	var a arena
	defer a.free()
	config := C.vm_clean_config{language: a.string(opts.Language)}
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	return m.open(func(model *C.vm_model, out **C.vm_session) C.vm_status {
		return C.vm_clean_new(model, &config, out)
	})
}

// DetectLanguage names the language spoken in mono audio, choosing among allowed if any are given.
// It blocks. The language is empty and the probability 0 when nobody speaks.
func (m *Model) DetectLanguage(pcm []float32, sampleRate int, allowed ...string) (string, float32, error) {
	if sampleRate < 0 {
		return "", 0, &Error{CodeInvalidArgument, "sampleRate is negative"}
	}
	var a arena
	defer a.free()
	list, n := a.strings(allowed)
	var language [64]C.char
	var probability C.float
	err := m.h.use(func(p unsafe.Pointer) C.vm_status {
		return C.vm_detect_language((*C.vm_model)(p), (*C.float)(unsafe.SliceData(pcm)), C.size_t(len(pcm)),
			C.uint32_t(sampleRate), list, n, &language[0], C.size_t(len(language)), &probability)
	})
	if err != nil {
		return "", 0, err
	}
	return C.GoString(&language[0]), float32(probability), nil
}
