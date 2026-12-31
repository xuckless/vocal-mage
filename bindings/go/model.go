package vocalmage

/*
#include "vocal_mage.h"
*/
import "C"

import (
	"context"
	"unsafe"
)

// Proxy says how a download connects: [Direct], or a proxy such as Proxy("http://host:port").
// The zero value is rejected, and the environment is never consulted.
type Proxy string

// Direct connects without a proxy.
const Direct Proxy = "direct"

// FetchOptions configures a download. Every field is required.
type FetchOptions struct {
	ID         string // a ModelInfo.ID
	CacheDir   string // holds one folder per model
	Proxy      Proxy
	OnProgress func(Progress) // nil for none
}

// FetchModel downloads what is missing and returns the model's folder, for LoadOptions.Dir.
// The warnings are returned with an error too. Cancelling ctx stops the download.
func FetchModel(ctx context.Context, opts FetchOptions) (string, []Warning, error) {
	err := required(field{"ID", opts.ID}, field{"CacheDir", opts.CacheDir}, field{"Proxy", string(opts.Proxy)})
	if err != nil {
		return "", nil, err
	}
	if err := ctx.Err(); err != nil {
		return "", nil, err
	}
	var a arena
	defer a.free()
	config := C.vm_fetch_config{id: a.string(opts.ID), cache_dir: a.string(opts.CacheDir)}
	if opts.Proxy != Direct {
		config.proxy = a.string(string(opts.Proxy))
	}
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	var out *C.vm_session
	err = check(func(failure *C.vm_error) C.vm_status { return C.vm_fetch_new(&config, &out, failure) })
	if err != nil {
		return "", nil, err
	}
	session := newSession(out)
	defer session.Close()
	var warnings []Warning
	for event, err := range session.Events(ctx) {
		if err != nil {
			return "", warnings, err
		}
		switch e := event.(type) {
		case Progress:
			if opts.OnProgress != nil {
				opts.OnProgress(e)
			}
		case Warning:
			warnings = append(warnings, e)
		case Cancelled:
			return "", warnings, &Error{CodeInvalidState, "the download was cancelled"}
		}
	}
	path := make([]C.char, 32<<10) // the longest path of any platform
	var length C.size_t
	err = check(func(failure *C.vm_error) C.vm_status {
		return C.vm_fetch_dir(&config, &path[0], C.size_t(len(path)), &length, failure)
	})
	if err != nil {
		return "", warnings, err
	}
	return C.GoStringN(&path[0], C.int(length)), warnings, nil
}

// LoadOptions says what to load. Every field is required.
type LoadOptions struct {
	ID      string // a ModelInfo.ID
	Dir     string // the folder holding its files
	Threads uint32 // that its work may use at once; 1 or more
}

// Model is a loaded model, shared by any number of sessions.
type Model struct{ h *handle }

// LoadModel reads a model from opts.Dir. It blocks and never uses the network.
func LoadModel(opts LoadOptions) (*Model, error) {
	if err := required(field{"ID", opts.ID}, field{"Dir", opts.Dir}); err != nil {
		return nil, err
	}
	if opts.Threads == 0 {
		return nil, invalid("Threads is 0")
	}
	var a arena
	defer a.free()
	config := C.vm_model_config{id: a.string(opts.ID), dir: a.string(opts.Dir), threads: C.uint32_t(opts.Threads)}
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	var out *C.vm_model
	err := check(func(failure *C.vm_error) C.vm_status { return C.vm_model_load(&config, &out, failure) })
	if err != nil {
		return nil, err
	}
	free := func(p unsafe.Pointer) { C.vm_model_free((*C.vm_model)(p)) }
	return &Model{newHandle("Model", unsafe.Pointer(out), free)}, nil
}

// Close frees the model. Sessions already open keep working. Closing again does nothing.
func (m *Model) Close() error {
	m.h.close()
	return nil
}

func (m *Model) use(call func(*C.vm_model, *C.vm_error) C.vm_status) error {
	return m.h.use(func(p unsafe.Pointer, failure *C.vm_error) C.vm_status {
		return call((*C.vm_model)(p), failure)
	})
}

// ListenOptions configures speech to text. Every field is required.
type ListenOptions struct {
	Language   string   // exactly as in ModelInfo.Languages
	SampleRate uint32   // of your audio
	Context    []string // names and terms to favour; []string{} for none
}

func (o ListenOptions) config(a *arena) (C.vm_stt_config, error) {
	var config C.vm_stt_config
	if err := required(field{"Language", o.Language}); err != nil {
		return config, err
	}
	if o.SampleRate == 0 {
		return config, invalid("SampleRate is 0")
	}
	if err := listed("Context", o.Context); err != nil {
		return config, err
	}
	config.language = a.string(o.Language)
	config.sample_rate = C.uint32_t(o.SampleRate)
	config.context, config.context_len = a.strings(o.Context)
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	return config, nil
}

// SpeakOptions configures text to speech. Every field is required.
type SpeakOptions struct {
	Language string
	Voice    string // a Voice.ID
	Seed     uint64 // the same seed, text and voice give the same speech, up to rounding; 0 is a seed like any other
}

func (o SpeakOptions) config(a *arena) (C.vm_tts_config, error) {
	var config C.vm_tts_config
	if err := required(field{"Language", o.Language}, field{"Voice", o.Voice}); err != nil {
		return config, err
	}
	config.language = a.string(o.Language)
	config.voice = a.string(o.Voice)
	config.seed = C.uint64_t(o.Seed)
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	return config, nil
}

// CleanOptions configures text cleanup.
type CleanOptions struct {
	Language string
}

// Transcript is what [Model.Transcribe] returns.
type Transcript struct {
	Words    []Word
	Warnings []Warning
}

// Speech is what [Model.Synthesize] returns: mono audio.
type Speech struct {
	Samples    []float32
	SampleRate uint32
	Warnings   []Warning
}

// result runs a one-call function and hands its result to read before freeing it.
func (m *Model) result(call func(*C.vm_model, **C.vm_result, *C.vm_error) C.vm_status, read func(*C.vm_result)) error {
	var out *C.vm_result
	err := m.use(func(model *C.vm_model, failure *C.vm_error) C.vm_status { return call(model, &out, failure) })
	if err != nil {
		return err
	}
	defer C.vm_result_free(out)
	read(out)
	return nil
}

// Transcribe returns the words in mono audio. It blocks until done.
func (m *Model) Transcribe(pcm []float32, opts ListenOptions) (Transcript, error) {
	var a arena
	defer a.free()
	var transcript Transcript
	config, err := opts.config(&a)
	if err != nil {
		return transcript, err
	}
	err = m.result(func(model *C.vm_model, out **C.vm_result, failure *C.vm_error) C.vm_status {
		return C.vm_transcribe(model, &config, (*C.float)(unsafe.SliceData(pcm)), C.size_t(len(pcm)), out, failure)
	}, func(r *C.vm_result) {
		transcript = Transcript{words(r.words, r.words_len), warningList(r)}
	})
	return transcript, err
}

// Synthesize speaks a whole text. It blocks until done.
func (m *Model) Synthesize(text string, opts SpeakOptions) (Speech, error) {
	var a arena
	defer a.free()
	var speech Speech
	config, err := opts.config(&a)
	if err != nil {
		return speech, err
	}
	err = m.result(func(model *C.vm_model, out **C.vm_result, failure *C.vm_error) C.vm_status {
		return C.vm_speak(model, &config, (*C.char)(unsafe.Pointer(unsafe.StringData(text))), C.size_t(len(text)),
			out, failure)
	}, func(r *C.vm_result) {
		speech = Speech{samples(r.samples, r.samples_len), uint32(r.sample_rate), warningList(r)}
	})
	return speech, err
}

func (m *Model) open(create func(*C.vm_model, **C.vm_session, *C.vm_error) C.vm_status) (*Session, error) {
	var out *C.vm_session
	err := m.use(func(model *C.vm_model, failure *C.vm_error) C.vm_status { return create(model, &out, failure) })
	if err != nil {
		return nil, err
	}
	return newSession(out), nil
}

// Listen opens a session that takes audio and gives words.
func (m *Model) Listen(opts ListenOptions) (*Session, error) {
	var a arena
	defer a.free()
	config, err := opts.config(&a)
	if err != nil {
		return nil, err
	}
	return m.open(func(model *C.vm_model, out **C.vm_session, failure *C.vm_error) C.vm_status {
		return C.vm_stt_new(model, &config, out, failure)
	})
}

// Speak opens a session that takes text and gives audio.
func (m *Model) Speak(opts SpeakOptions) (*Session, error) {
	var a arena
	defer a.free()
	config, err := opts.config(&a)
	if err != nil {
		return nil, err
	}
	return m.open(func(model *C.vm_model, out **C.vm_session, failure *C.vm_error) C.vm_status {
		return C.vm_tts_new(model, &config, out, failure)
	})
}

// Clean opens a session that takes text and gives cleaned text.
func (m *Model) Clean(opts CleanOptions) (*Session, error) {
	if err := required(field{"Language", opts.Language}); err != nil {
		return nil, err
	}
	var a arena
	defer a.free()
	config := C.vm_clean_config{language: a.string(opts.Language)}
	config.struct_size = C.size_t(unsafe.Sizeof(config))
	return m.open(func(model *C.vm_model, out **C.vm_session, failure *C.vm_error) C.vm_status {
		return C.vm_clean_new(model, &config, out, failure)
	})
}

// DetectLanguage names the language spoken in mono audio, choosing among allowed; []string{} means any.
// It blocks. The language is empty and the probability 0 when nobody speaks.
func (m *Model) DetectLanguage(pcm []float32, sampleRate uint32, allowed []string) (string, float32, error) {
	if sampleRate == 0 {
		return "", 0, invalid("sampleRate is 0")
	}
	if err := listed("allowed", allowed); err != nil {
		return "", 0, err
	}
	var a arena
	defer a.free()
	list, n := a.strings(allowed)
	var language [64]C.char
	var probability C.float
	err := m.use(func(model *C.vm_model, failure *C.vm_error) C.vm_status {
		return C.vm_detect_language(model, (*C.float)(unsafe.SliceData(pcm)), C.size_t(len(pcm)),
			C.uint32_t(sampleRate), list, n, &language[0], C.size_t(len(language)), &probability, failure)
	})
	if err != nil {
		return "", 0, err
	}
	return C.GoString(&language[0]), float32(probability), nil
}
