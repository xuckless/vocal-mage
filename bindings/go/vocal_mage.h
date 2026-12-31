/* vocal-mage: on-device speech to text and text to speech.
 *
 * Load a model, open a session, push audio or text, read events with vm_next.
 *
 * Strings are UTF-8. Input is copied. A NULL object gives VM_INVALID_ARGUMENT, except in the *_free functions, which
 * accept NULL. Functions that fail set a message for this thread: see vm_last_error.
 *
 * Threads: models may be shared freely. On one session, different threads may push, finish, cancel and read, but only
 * one may be inside vm_next at a time, and vm_session_free must not race any other call on that session.
 *
 * Config structs begin with struct_size: set it to sizeof the struct. Zero the rest before filling it in. */
#ifndef VOCAL_MAGE_H
#define VOCAL_MAGE_H

#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32) && !defined(VM_STATIC)
#define VM_API __declspec(dllimport)
#else
#define VM_API
#endif

#ifdef __cplusplus
extern "C" {
#endif

#define VM_ABI_VERSION 1u

typedef int32_t vm_status;
enum {
    VM_OK = 0,
    VM_TIMEOUT = 1,          /* vm_next: no event yet */
    VM_END = 2,              /* vm_next: the final event was already read */
    VM_WOULD_BLOCK = 3,      /* the input queue is full and nothing was taken: read events, then push again */
    VM_INVALID_ARGUMENT = -1,
    VM_INVALID_STATE = -2,   /* push after finish, cancel or the end */
    VM_UNSUPPORTED = -3,     /* this model cannot do that */
    VM_MODEL_ERROR = -4,     /* model files are missing, damaged or failed to run */
    VM_NETWORK_ERROR = -5,
    VM_INTERNAL = -6
};

typedef int32_t vm_job;
enum { VM_JOB_LISTEN = 0, VM_JOB_SPEAK = 1, VM_JOB_DETECT_LANGUAGE = 2, VM_JOB_CLEAN = 3 };

/* vm_model_info.capabilities */
enum { VM_CAP_PARTIALS = 1, VM_CAP_END_OF_TURN_PROBABILITY = 2, VM_CAP_CONTEXT = 4 };

typedef int32_t vm_event_type;
enum {
    VM_EVENT_SPEECH_START = 0,  /* time */
    VM_EVENT_PARTIAL = 1,       /* words; replaces the previous partial */
    VM_EVENT_COMMIT = 2,        /* words; final */
    VM_EVENT_END_OF_TURN = 3,   /* time, probability */
    VM_EVENT_AUDIO = 4,         /* samples, sample_rate */
    VM_EVENT_TEXT = 5,          /* text; the next piece of cleaned text */
    VM_EVENT_PROGRESS = 6,      /* bytes_done, bytes_total */
    /* Exactly one of these ends every session. */
    VM_EVENT_DONE = 7,
    VM_EVENT_CANCELLED = 8,
    VM_EVENT_ERROR = 9          /* code, text */
};

typedef struct vm_model vm_model;
typedef struct vm_session vm_session;

typedef struct vm_word {
    const char *text;
    float start; /* seconds from the start of the session */
    float end;
    int32_t join; /* 1: written without a space before it */
} vm_word;

/* Fields not named for an event's type are zero. */
typedef struct vm_event {
    vm_event_type type;
    vm_status code;
    float time;
    float probability; /* -1 when the model gives none */
    const vm_word *words;
    size_t words_len;
    const float *samples; /* mono */
    size_t samples_len;
    uint32_t sample_rate;
    const char *text;
    uint64_t bytes_done;
    uint64_t bytes_total;
} vm_event;

typedef struct vm_voice {
    const char *id;
    const char *name;
    const char *language;
    const char *license;
    const char *credit;
} vm_voice;

typedef struct vm_model_info {
    const char *id;
    const char *name;
    vm_job job;
    uint32_t capabilities;
    const char *const *languages;
    size_t languages_len;
    const char *const *tested_languages;
    size_t tested_languages_len;
    const vm_voice *voices;
    size_t voices_len;
    const char *license;
    const char *credit;
    const char *source;
    uint64_t download_size; /* bytes */
} vm_model_info;

typedef struct vm_model_config {
    size_t struct_size;
    const char *id;  /* a vm_model_info.id */
    const char *dir; /* the folder holding its files */
} vm_model_config;

typedef struct vm_stt_config {
    size_t struct_size;
    const char *language;
    uint32_t sample_rate; /* of the audio you push */
    const char *const *context; /* names and terms to favour, or NULL */
    size_t context_len;
} vm_stt_config;

typedef struct vm_tts_config {
    size_t struct_size;
    const char *language;
    const char *voice; /* a vm_voice.id, or NULL for the model's first */
} vm_tts_config;

typedef struct vm_clean_config {
    size_t struct_size;
    const char *language;
} vm_clean_config;

typedef struct vm_fetch_config {
    size_t struct_size;
    const char *id;        /* a vm_model_info.id */
    const char *cache_dir; /* holds one folder per model; NULL for the per-user default */
} vm_fetch_config;

VM_API uint32_t vm_abi_version(void);
/* Why the last call on this thread failed. Never NULL. Valid until this thread's next vm_ call. */
VM_API const char *vm_last_error(void);

/* The models this library knows. Static: valid for the life of the process. */
VM_API size_t vm_catalogue_len(void);
VM_API const vm_model_info *vm_catalogue_get(size_t i); /* NULL when out of range */

/* Reads files and blocks; never uses the network. Free with vm_model_free. */
VM_API vm_status vm_model_load(const vm_model_config *config, vm_model **out);
/* Sessions already open keep working. */
VM_API void vm_model_free(vm_model *model);

/* Free each session with vm_session_free. */
VM_API vm_status vm_stt_new(const vm_model *model, const vm_stt_config *config, vm_session **out);
VM_API vm_status vm_tts_new(const vm_model *model, const vm_tts_config *config, vm_session **out);
VM_API vm_status vm_clean_new(const vm_model *model, const vm_clean_config *config, vm_session **out);
/* Downloads what is missing. Takes no input. */
VM_API vm_status vm_fetch_new(const vm_fetch_config *config, vm_session **out);
/* Where that model's files are once fetched, for vm_model_config.dir. Writes a NUL-terminated path; *len gets its
 * length without the NUL. VM_INVALID_ARGUMENT if cap is too small, with *len set. */
VM_API vm_status vm_fetch_dir(const vm_fetch_config *config, char *path, size_t cap, size_t *len);

/* None of these wait. Audio is mono, f32 in [-1, 1]. */
VM_API vm_status vm_push_f32(vm_session *session, const float *pcm, size_t n);
VM_API vm_status vm_push_i16(vm_session *session, const int16_t *pcm, size_t n);
VM_API vm_status vm_push_text(vm_session *session, const char *utf8, size_t n);
VM_API vm_status vm_finish(vm_session *session);
VM_API vm_status vm_cancel(vm_session *session);

/* timeout_ms: 0 polls, -1 waits. On VM_OK, *out is valid until the next vm_next or free on this session. */
VM_API vm_status vm_next(vm_session *session, int32_t timeout_ms, const vm_event **out);
/* Cancels if still running, waits for the worker, then releases. */
VM_API void vm_session_free(vm_session *session);

/* Needs a VM_JOB_DETECT_LANGUAGE model. allowed: codes to choose among, or NULL for any. Blocks. Writes "" and 0 when
 * nobody speaks. */
VM_API vm_status vm_detect_language(const vm_model *model, const float *pcm, size_t n, uint32_t sample_rate,
                                    const char *const *allowed, size_t allowed_len, char *language, size_t cap,
                                    float *probability);

#ifdef __cplusplus
}
#endif
#endif
