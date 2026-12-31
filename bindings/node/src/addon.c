/* Node-API over vocal_mage.h: translates types, nothing more. index.js has checked every option before it gets here.
 *
 * Only calls that finish on their own go to the libuv pool (load, one-call functions, free). Events are polled with
 * vm_next(0) from JS timers, so no thread is ever parked waiting for one. */
#define NAPI_VERSION 8
#include <node_api.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "vocal_mage.h"

/* What a JS external points at. ptr is NULL once freed. */
typedef struct {
    void *ptr;
} Handle;

typedef enum { JOB_LOAD, JOB_DETECT, JOB_TRANSCRIBE, JOB_SYNTHESIZE, JOB_FREE_SESSION } JobKind;

/* A call on the pool, with its own copy of every input. */
typedef struct {
    JobKind kind;
    napi_async_work work;
    napi_deferred deferred; /* NULL: nobody waits */
    vm_status status;
    vm_error error;
    char *id, *dir, *language, *voice, *text;
    size_t text_len;
    float *pcm;
    size_t pcm_len;
    char **list; /* context or allowed languages */
    size_t list_len;
    uint32_t rate, threads;
    uint64_t seed;
    vm_model *model;
    vm_session *session;
    vm_result *result;
    char detected[32];
    float probability;
} Job;

static napi_value string(napi_env env, const char *s) {
    napi_value v = NULL;
    napi_create_string_utf8(env, s, NAPI_AUTO_LENGTH, &v);
    return v;
}

static napi_value number(napi_env env, double n) {
    napi_value v = NULL;
    napi_create_double(env, n, &v);
    return v;
}

static napi_value boolean(napi_env env, bool b) {
    napi_value v = NULL;
    napi_get_boolean(env, b, &v);
    return v;
}

static void set(napi_env env, napi_value object, const char *key, napi_value value) {
    napi_set_named_property(env, object, key, value);
}

static const char *code_name(vm_status status) {
    switch (status) {
    case VM_WOULD_BLOCK: return "would_block";
    case VM_INVALID_ARGUMENT: return "invalid_argument";
    case VM_INVALID_STATE: return "invalid_state";
    case VM_UNSUPPORTED: return "unsupported";
    case VM_MODEL_ERROR: return "model_error";
    case VM_NETWORK_ERROR: return "network_error";
    default: return "internal";
    }
}

static const char *warning_name(vm_warning_code code) {
    static const char *const names[] = {"clipped_input", "dropped_speech", "skipped_text", "kept_original",
                                        "download_restarted"};
    return code >= 0 && code <= VM_WARNING_DOWNLOAD_RESTARTED ? names[code] : "unknown";
}

static napi_value make_error(napi_env env, vm_status status, const char *message) {
    napi_value error = NULL;
    napi_create_error(env, string(env, code_name(status)), string(env, message), &error);
    return error;
}

static napi_value fail(napi_env env, vm_status status, const char *message) {
    napi_throw(env, make_error(env, status, message));
    return NULL;
}

/* Throws unless VM_OK. */
static napi_value check(napi_env env, vm_status status, const vm_error *error) {
    if (status != VM_OK) return fail(env, status, error->message);
    return NULL;
}

static void args(napi_env env, napi_callback_info info, size_t n, napi_value *argv) {
    napi_get_cb_info(env, info, &n, argv, NULL, NULL);
}

/* A malloc'd copy, or NULL after throwing. */
static char *copy_string(napi_env env, napi_value v, const char *what) {
    size_t len = 0;
    if (napi_get_value_string_utf8(env, v, NULL, 0, &len) != napi_ok) {
        fail(env, VM_INVALID_ARGUMENT, what);
        return NULL;
    }
    char *out = malloc(len + 1);
    if (!out) {
        fail(env, VM_INTERNAL, "out of memory");
        return NULL;
    }
    napi_get_value_string_utf8(env, v, out, len + 1, &len);
    return out;
}

/* As copy_string, with null giving NULL and no throw. */
static bool nullable_string(napi_env env, napi_value v, const char *what, char **out) {
    napi_valuetype type = napi_undefined;
    napi_typeof(env, v, &type);
    *out = type == napi_null ? NULL : copy_string(env, v, what);
    return *out || type == napi_null;
}

static void free_strings(char **items, size_t n) {
    for (size_t i = 0; items && i < n; i++) free(items[i]);
    free(items);
}

static bool copy_strings(napi_env env, napi_value v, const char *what, char ***out, size_t *out_len) {
    *out = NULL;
    *out_len = 0;
    uint32_t n = 0;
    if (napi_get_array_length(env, v, &n) != napi_ok) {
        fail(env, VM_INVALID_ARGUMENT, what);
        return false;
    }
    if (n == 0) return true;
    char **items = calloc(n, sizeof *items);
    if (!items) {
        fail(env, VM_INTERNAL, "out of memory");
        return false;
    }
    for (uint32_t i = 0; i < n; i++) {
        napi_value item = NULL;
        napi_get_element(env, v, i, &item);
        items[i] = copy_string(env, item, what);
        if (!items[i]) {
            free_strings(items, n);
            return false;
        }
    }
    *out = items;
    *out_len = n;
    return true;
}

static Handle *handle_of(napi_env env, napi_value v) {
    void *data = NULL;
    if (napi_get_value_external(env, v, &data) != napi_ok || !data || !((Handle *)data)->ptr) {
        fail(env, VM_INVALID_STATE, "the object is closed");
        return NULL;
    }
    return data;
}

/* index.js frees what is collected, with a warning. Only an exiting process gets here with something still open. */
static void finalize_model(napi_env env, void *data, void *hint) {
    (void)env, (void)hint;
    Handle *handle = data;
    if (handle->ptr) fputs("vocal-mage: warning: a model was not closed\n", stderr);
    vm_model_free(handle->ptr);
    free(handle);
}

static void finalize_session(napi_env env, void *data, void *hint) {
    (void)env, (void)hint;
    Handle *handle = data;
    if (handle->ptr) fputs("vocal-mage: warning: a session was not closed\n", stderr);
    vm_session_free(handle->ptr);
    free(handle);
}

/* NULL after throwing, and then the caller still owns ptr. */
static napi_value wrap(napi_env env, void *ptr, napi_finalize finalize) {
    Handle *handle = malloc(sizeof *handle);
    napi_value out = NULL;
    if (handle) {
        handle->ptr = ptr;
        if (napi_create_external(env, handle, finalize, NULL, &out) == napi_ok) return out;
        free(handle);
    }
    return fail(env, VM_INTERNAL, "out of memory");
}

static napi_value words(napi_env env, const vm_word *items, size_t n) {
    napi_value out = NULL;
    napi_create_array_with_length(env, n, &out);
    for (size_t i = 0; i < n; i++) {
        napi_value word = NULL;
        napi_create_object(env, &word);
        set(env, word, "text", string(env, items[i].text));
        set(env, word, "start", number(env, items[i].start));
        set(env, word, "end", number(env, items[i].end));
        set(env, word, "join", boolean(env, items[i].join != 0));
        napi_set_element(env, out, (uint32_t)i, word);
    }
    return out;
}

static napi_value samples(napi_env env, const float *pcm, size_t n) {
    napi_value buffer = NULL, out = NULL;
    void *data = NULL;
    if (napi_create_arraybuffer(env, n * sizeof *pcm, &data, &buffer) != napi_ok)
        return fail(env, VM_INTERNAL, "out of memory");
    if (n) memcpy(data, pcm, n * sizeof *pcm);
    napi_create_typedarray(env, napi_float32_array, n, buffer, 0, &out);
    return out;
}

static napi_value warnings(napi_env env, const vm_warning *items, size_t n) {
    napi_value out = NULL;
    napi_create_array_with_length(env, n, &out);
    for (size_t i = 0; i < n; i++) {
        napi_value warning = NULL;
        napi_create_object(env, &warning);
        set(env, warning, "code", string(env, warning_name(items[i].code)));
        set(env, warning, "message", string(env, items[i].message));
        napi_set_element(env, out, (uint32_t)i, warning);
    }
    return out;
}

/* ---- jobs on the libuv pool ---- */

static void job_drop(Job *job) {
    free(job->id);
    free(job->dir);
    free(job->language);
    free(job->voice);
    free(job->text);
    free(job->pcm);
    free_strings(job->list, job->list_len);
    vm_result_free(job->result);
    free(job);
}

static void job_execute(napi_env env, void *data) {
    (void)env;
    Job *job = data;
    switch (job->kind) {
    case JOB_LOAD: {
        vm_model_config config = {
            .struct_size = sizeof config, .id = job->id, .dir = job->dir, .threads = job->threads};
        job->status = vm_model_load(&config, &job->model, &job->error);
        break;
    }
    case JOB_DETECT:
        job->status = vm_detect_language(job->model, job->pcm, job->pcm_len, job->rate,
                                         (const char *const *)job->list, job->list_len, job->detected,
                                         sizeof job->detected, &job->probability, &job->error);
        break;
    case JOB_TRANSCRIBE: {
        vm_stt_config config = {.struct_size = sizeof config,
                                .language = job->language,
                                .sample_rate = job->rate,
                                .context = (const char *const *)job->list,
                                .context_len = job->list_len};
        job->status = vm_transcribe(job->model, &config, job->pcm, job->pcm_len, &job->result, &job->error);
        break;
    }
    case JOB_SYNTHESIZE: {
        vm_tts_config config = {
            .struct_size = sizeof config, .language = job->language, .voice = job->voice, .seed = job->seed};
        job->status = vm_speak(job->model, &config, job->text, job->text_len, &job->result, &job->error);
        break;
    }
    case JOB_FREE_SESSION:
        vm_session_free(job->session);
        break;
    }
}

/* The value a successful job resolves to, or NULL with an exception pending. */
static napi_value job_value(napi_env env, Job *job) {
    napi_value out = NULL;
    if (job->kind == JOB_LOAD) {
        out = wrap(env, job->model, finalize_model);
        if (!out) vm_model_free(job->model);
    } else if (job->kind == JOB_DETECT) {
        if (!job->detected[0]) {
            napi_get_null(env, &out);
            return out;
        }
        napi_create_object(env, &out);
        set(env, out, "language", string(env, job->detected));
        set(env, out, "probability", number(env, job->probability));
    } else {
        const vm_result *result = job->result;
        napi_create_object(env, &out);
        if (job->kind == JOB_TRANSCRIBE) {
            set(env, out, "words", words(env, result->words, result->words_len));
        } else {
            napi_value audio = samples(env, result->samples, result->samples_len);
            if (!audio) return NULL;
            set(env, out, "samples", audio);
            set(env, out, "sampleRate", number(env, result->sample_rate));
        }
        set(env, out, "warnings", warnings(env, result->warnings, result->warnings_len));
    }
    return out;
}

static void job_complete(napi_env env, napi_status status, void *data) {
    Job *job = data;
    if (status != napi_ok) {
        job->status = VM_INTERNAL;
        snprintf(job->error.message, sizeof job->error.message, "the job did not run");
    }
    if (job->deferred) {
        if (job->status != VM_OK) {
            napi_reject_deferred(env, job->deferred, make_error(env, job->status, job->error.message));
        } else {
            napi_value result = job_value(env, job);
            if (result) {
                napi_resolve_deferred(env, job->deferred, result);
            } else {
                napi_value error = NULL;
                napi_get_and_clear_last_exception(env, &error);
                napi_reject_deferred(env, job->deferred, error);
            }
        }
    }
    napi_delete_async_work(env, job->work);
    job_drop(job);
}

static void job_queue(napi_env env, Job *job) {
    napi_create_async_work(env, NULL, string(env, "vocal-mage"), job_execute, job_complete, job, &job->work);
    napi_queue_async_work(env, job->work);
}

static Job *job_new(napi_env env, JobKind kind) {
    Job *job = calloc(1, sizeof *job);
    if (!job) {
        fail(env, VM_INTERNAL, "out of memory");
        return NULL;
    }
    job->kind = kind;
    return job;
}

/* Queue the job and return its promise, or drop it if an argument was wrong. */
static napi_value job_start(napi_env env, Job *job, bool ready) {
    napi_value promise = NULL;
    if (!ready) {
        job_drop(job);
        return NULL;
    }
    napi_create_promise(env, &job->deferred, &promise);
    job_queue(env, job);
    return promise;
}

/* Copy audio into the job as f32. */
static bool copy_pcm(napi_env env, napi_value v, Job *job) {
    napi_typedarray_type type;
    size_t len = 0;
    void *data = NULL;
    if (napi_get_typedarray_info(env, v, &type, &len, &data, NULL, NULL) != napi_ok ||
        (type != napi_float32_array && type != napi_int16_array)) {
        fail(env, VM_INVALID_ARGUMENT, "pcm must be a Float32Array or an Int16Array");
        return false;
    }
    job->pcm = malloc(len ? len * sizeof *job->pcm : 1);
    if (!job->pcm) {
        fail(env, VM_INTERNAL, "out of memory");
        return false;
    }
    job->pcm_len = len;
    if (type == napi_float32_array) {
        if (len) memcpy(job->pcm, data, len * sizeof *job->pcm);
    } else {
        for (size_t i = 0; i < len; i++) job->pcm[i] = ((const int16_t *)data)[i] / 32768.0f;
    }
    return true;
}

static bool copy_text(napi_env env, napi_value v, char **out, size_t *len) {
    napi_get_value_string_utf8(env, v, NULL, 0, len);
    *out = copy_string(env, v, "text must be a string");
    return *out != NULL;
}

/* load(id, dir, threads) -> Promise<model> */
static napi_value js_load(napi_env env, napi_callback_info info) {
    napi_value argv[3];
    args(env, info, 3, argv);
    Job *job = job_new(env, JOB_LOAD);
    if (!job) return NULL;
    napi_get_value_uint32(env, argv[2], &job->threads);
    return job_start(env, job,
                     (job->id = copy_string(env, argv[0], "id must be a string")) &&
                         (job->dir = copy_string(env, argv[1], "dir must be a string")));
}

/* The next three need the model kept open until they settle. */

/* detect(model, pcm, sampleRate, allowed) -> Promise<{language, probability} | null> */
static napi_value js_detect(napi_env env, napi_callback_info info) {
    napi_value argv[4];
    args(env, info, 4, argv);
    Handle *model = handle_of(env, argv[0]);
    Job *job = model ? job_new(env, JOB_DETECT) : NULL;
    if (!job) return NULL;
    job->model = model->ptr;
    napi_get_value_uint32(env, argv[2], &job->rate);
    return job_start(env, job,
                     copy_pcm(env, argv[1], job) &&
                         copy_strings(env, argv[3], "allowed must be strings", &job->list, &job->list_len));
}

/* transcribe(model, pcm, language, sampleRate, context) -> Promise<{words, warnings}> */
static napi_value js_transcribe(napi_env env, napi_callback_info info) {
    napi_value argv[5];
    args(env, info, 5, argv);
    Handle *model = handle_of(env, argv[0]);
    Job *job = model ? job_new(env, JOB_TRANSCRIBE) : NULL;
    if (!job) return NULL;
    job->model = model->ptr;
    napi_get_value_uint32(env, argv[3], &job->rate);
    return job_start(env, job,
                     copy_pcm(env, argv[1], job) &&
                         (job->language = copy_string(env, argv[2], "language must be a string")) &&
                         copy_strings(env, argv[4], "context must be strings", &job->list, &job->list_len));
}

/* synthesize(model, text, language, voice, seed) -> Promise<{samples, sampleRate, warnings}> */
static napi_value js_synthesize(napi_env env, napi_callback_info info) {
    napi_value argv[5];
    args(env, info, 5, argv);
    Handle *model = handle_of(env, argv[0]);
    Job *job = model ? job_new(env, JOB_SYNTHESIZE) : NULL;
    if (!job) return NULL;
    job->model = model->ptr;
    bool lossless = false;
    napi_get_value_bigint_uint64(env, argv[4], &job->seed, &lossless);
    return job_start(env, job,
                     copy_text(env, argv[1], &job->text, &job->text_len) &&
                         (job->language = copy_string(env, argv[2], "language must be a string")) &&
                         (job->voice = copy_string(env, argv[3], "voice must be a string")));
}

static napi_value js_free_model(napi_env env, napi_callback_info info) {
    napi_value argv[1];
    args(env, info, 1, argv);
    Handle *model = handle_of(env, argv[0]);
    if (!model) return NULL;
    vm_model_free(model->ptr);
    model->ptr = NULL;
    return NULL;
}

/* Freeing waits for the worker, so it happens off the event loop. It also cancels. */
static napi_value js_free_session(napi_env env, napi_callback_info info) {
    napi_value argv[1];
    args(env, info, 1, argv);
    Handle *session = handle_of(env, argv[0]);
    Job *job = session ? job_new(env, JOB_FREE_SESSION) : NULL;
    if (!job) return NULL;
    job->session = session->ptr;
    session->ptr = NULL;
    /* Stop the work now, not when the pool gets to it. A failure would surface in the free that follows. */
    vm_error error;
    vm_cancel(job->session, &error);
    job_queue(env, job);
    return NULL;
}

/* ---- sessions ---- */

static napi_value new_session(napi_env env, vm_status status, vm_session *session, const vm_error *error) {
    if (status != VM_OK) return check(env, status, error);
    napi_value out = wrap(env, session, finalize_session);
    if (!out) vm_session_free(session);
    return out;
}

/* listen(model, language, sampleRate, context) */
static napi_value js_listen(napi_env env, napi_callback_info info) {
    napi_value argv[4], out = NULL;
    args(env, info, 4, argv);
    Handle *model = handle_of(env, argv[0]);
    if (!model) return NULL;
    vm_stt_config config = {.struct_size = sizeof config};
    napi_get_value_uint32(env, argv[2], &config.sample_rate);
    char *language = copy_string(env, argv[1], "language must be a string");
    char **context = NULL;
    size_t context_len = 0;
    if (language && copy_strings(env, argv[3], "context must be strings", &context, &context_len)) {
        config.language = language;
        config.context = (const char *const *)context;
        config.context_len = context_len;
        vm_session *session = NULL;
        vm_error error;
        vm_status status = vm_stt_new(model->ptr, &config, &session, &error);
        out = new_session(env, status, session, &error);
    }
    free(language);
    free_strings(context, context_len);
    return out;
}

/* speak(model, language, voice, seed) */
static napi_value js_speak(napi_env env, napi_callback_info info) {
    napi_value argv[4], out = NULL;
    args(env, info, 4, argv);
    Handle *model = handle_of(env, argv[0]);
    if (!model) return NULL;
    vm_tts_config config = {.struct_size = sizeof config};
    bool lossless = false;
    napi_get_value_bigint_uint64(env, argv[3], &config.seed, &lossless);
    char *language = copy_string(env, argv[1], "language must be a string");
    char *voice = language ? copy_string(env, argv[2], "voice must be a string") : NULL;
    if (voice) {
        config.language = language;
        config.voice = voice;
        vm_session *session = NULL;
        vm_error error;
        vm_status status = vm_tts_new(model->ptr, &config, &session, &error);
        out = new_session(env, status, session, &error);
    }
    free(language);
    free(voice);
    return out;
}

/* clean(model, language) */
static napi_value js_clean(napi_env env, napi_callback_info info) {
    napi_value argv[2];
    args(env, info, 2, argv);
    Handle *model = handle_of(env, argv[0]);
    if (!model) return NULL;
    char *language = copy_string(env, argv[1], "language must be a string");
    if (!language) return NULL;
    vm_clean_config config = {.struct_size = sizeof config, .language = language};
    vm_session *session = NULL;
    vm_error error;
    vm_status status = vm_clean_new(model->ptr, &config, &session, &error);
    napi_value out = new_session(env, status, session, &error);
    free(language);
    return out;
}

/* fetch(id, cacheDir, proxy) and fetchDir(id, cacheDir, proxy) */
static napi_value with_fetch_config(napi_env env, napi_callback_info info,
                                    napi_value (*use)(napi_env, const vm_fetch_config *)) {
    napi_value argv[3], out = NULL;
    args(env, info, 3, argv);
    char *id = copy_string(env, argv[0], "id must be a string");
    char *cache_dir = id ? copy_string(env, argv[1], "cacheDir must be a string") : NULL;
    char *proxy = NULL;
    if (cache_dir && nullable_string(env, argv[2], "proxy must be a string or null", &proxy)) {
        vm_fetch_config config = {.struct_size = sizeof config, .id = id, .cache_dir = cache_dir, .proxy = proxy};
        out = use(env, &config);
    }
    free(id);
    free(cache_dir);
    free(proxy);
    return out;
}

static napi_value start_fetch(napi_env env, const vm_fetch_config *config) {
    vm_session *session = NULL;
    vm_error error;
    vm_status status = vm_fetch_new(config, &session, &error);
    return new_session(env, status, session, &error);
}

static napi_value find_fetch_dir(napi_env env, const vm_fetch_config *config) {
    size_t len = 0;
    vm_error error;
    /* The first call only measures. */
    vm_status status = vm_fetch_dir(config, NULL, 0, &len, &error);
    if (len == 0) return check(env, status, &error);
    char *path = malloc(len + 1);
    if (!path) return fail(env, VM_INTERNAL, "out of memory");
    status = vm_fetch_dir(config, path, len + 1, &len, &error);
    napi_value out = status == VM_OK ? string(env, path) : check(env, status, &error);
    free(path);
    return out;
}

static napi_value js_fetch(napi_env env, napi_callback_info info) {
    return with_fetch_config(env, info, start_fetch);
}

static napi_value js_fetch_dir(napi_env env, napi_callback_info info) {
    return with_fetch_config(env, info, find_fetch_dir);
}

/* push(session, Float32Array | Int16Array | string) */
static napi_value js_push(napi_env env, napi_callback_info info) {
    napi_value argv[2];
    args(env, info, 2, argv);
    Handle *session = handle_of(env, argv[0]);
    if (!session) return NULL;

    vm_error error;
    napi_valuetype kind = napi_undefined;
    napi_typeof(env, argv[1], &kind);
    if (kind == napi_string) {
        char *text = NULL;
        size_t len = 0;
        if (!copy_text(env, argv[1], &text, &len)) return NULL;
        vm_status status = vm_push_text(session->ptr, text, len, &error);
        free(text);
        return check(env, status, &error);
    }

    napi_typedarray_type type;
    size_t len = 0;
    void *data = NULL;
    if (napi_get_typedarray_info(env, argv[1], &type, &len, &data, NULL, NULL) == napi_ok) {
        if (type == napi_float32_array) return check(env, vm_push_f32(session->ptr, data, len, &error), &error);
        if (type == napi_int16_array) return check(env, vm_push_i16(session->ptr, data, len, &error), &error);
    }
    return fail(env, VM_INVALID_ARGUMENT, "push takes a Float32Array, an Int16Array or a string");
}

static napi_value control(napi_env env, napi_callback_info info, vm_status (*call)(vm_session *, vm_error *)) {
    napi_value argv[1];
    args(env, info, 1, argv);
    Handle *session = handle_of(env, argv[0]);
    if (!session) return NULL;
    vm_error error;
    vm_status status = call(session->ptr, &error);
    return check(env, status, &error);
}

static napi_value js_finish(napi_env env, napi_callback_info info) { return control(env, info, vm_finish); }
static napi_value js_cancel(napi_env env, napi_callback_info info) { return control(env, info, vm_cancel); }

/* next(session) -> event, null at the end, undefined when there is none yet. Never waits. */
static napi_value js_next(napi_env env, napi_callback_info info) {
    static const char *const types[] = {"speechStart", "partial",  "commit", "endOfTurn", "audio",  "text",
                                        "progress",    "done",     "cancelled", "error",  "warning"};
    napi_value argv[1], out = NULL;
    args(env, info, 1, argv);
    Handle *session = handle_of(env, argv[0]);
    if (!session) return NULL;

    const vm_event *event = NULL;
    vm_error error;
    vm_status status = vm_next(session->ptr, 0, &event, &error);
    if (status == VM_TIMEOUT) return NULL;
    if (status == VM_END) {
        napi_get_null(env, &out);
        return out;
    }
    if (status != VM_OK) return check(env, status, &error);
    if (event->type < 0 || event->type > VM_EVENT_WARNING) return fail(env, VM_INTERNAL, "unknown event type");

    napi_create_object(env, &out);
    set(env, out, "type", string(env, types[event->type]));
    switch (event->type) {
    case VM_EVENT_SPEECH_START:
        set(env, out, "time", number(env, event->time));
        break;
    case VM_EVENT_PARTIAL:
    case VM_EVENT_COMMIT:
        set(env, out, "words", words(env, event->words, event->words_len));
        break;
    case VM_EVENT_END_OF_TURN: {
        napi_value probability = NULL;
        if (event->probability < 0)
            napi_get_null(env, &probability);
        else
            probability = number(env, event->probability);
        set(env, out, "time", number(env, event->time));
        set(env, out, "probability", probability);
        break;
    }
    case VM_EVENT_AUDIO: {
        napi_value audio = samples(env, event->samples, event->samples_len);
        if (!audio) return NULL;
        set(env, out, "samples", audio);
        set(env, out, "sampleRate", number(env, event->sample_rate));
        break;
    }
    case VM_EVENT_TEXT:
        set(env, out, "text", string(env, event->text));
        break;
    case VM_EVENT_PROGRESS:
        set(env, out, "bytesDone", number(env, (double)event->bytes_done));
        set(env, out, "bytesTotal", number(env, (double)event->bytes_total));
        break;
    case VM_EVENT_WARNING:
        set(env, out, "code", string(env, warning_name(event->warning)));
        set(env, out, "message", string(env, event->text));
        break;
    case VM_EVENT_ERROR:
        set(env, out, "code", string(env, code_name(event->code)));
        set(env, out, "message", string(env, event->text));
        break;
    }
    return out;
}

/* ---- catalogue ---- */

static napi_value string_list(napi_env env, const char *const *items, size_t n) {
    napi_value out = NULL;
    napi_create_array_with_length(env, n, &out);
    for (size_t i = 0; i < n; i++) napi_set_element(env, out, (uint32_t)i, string(env, items[i]));
    return out;
}

static napi_value js_catalogue(napi_env env, napi_callback_info info) {
    (void)info;
    static const char *const jobs[] = {"listen", "speak", "detectLanguage", "clean"};
    napi_value out = NULL;
    size_t n = vm_catalogue_len();
    napi_create_array_with_length(env, n, &out);
    for (size_t i = 0; i < n; i++) {
        const vm_model_info *m = vm_catalogue_get(i);
        napi_value model = NULL, capabilities = NULL, voices = NULL;
        napi_create_object(env, &model);
        napi_create_object(env, &capabilities);
        napi_create_array_with_length(env, m->voices_len, &voices);
        set(env, capabilities, "partials", boolean(env, m->capabilities & VM_CAP_PARTIALS));
        set(env, capabilities, "endOfTurnProbability",
            boolean(env, m->capabilities & VM_CAP_END_OF_TURN_PROBABILITY));
        set(env, capabilities, "context", boolean(env, m->capabilities & VM_CAP_CONTEXT));
        for (size_t v = 0; v < m->voices_len; v++) {
            const vm_voice *info_voice = &m->voices[v];
            napi_value voice = NULL;
            napi_create_object(env, &voice);
            set(env, voice, "id", string(env, info_voice->id));
            set(env, voice, "name", string(env, info_voice->name));
            set(env, voice, "language", string(env, info_voice->language));
            set(env, voice, "license", string(env, info_voice->license));
            set(env, voice, "credit", string(env, info_voice->credit));
            napi_set_element(env, voices, (uint32_t)v, voice);
        }
        set(env, model, "id", string(env, m->id));
        set(env, model, "name", string(env, m->name));
        set(env, model, "job", string(env, m->job >= 0 && m->job <= VM_JOB_CLEAN ? jobs[m->job] : "unknown"));
        set(env, model, "capabilities", capabilities);
        set(env, model, "languages", string_list(env, m->languages, m->languages_len));
        set(env, model, "testedLanguages", string_list(env, m->tested_languages, m->tested_languages_len));
        set(env, model, "voices", voices);
        set(env, model, "license", string(env, m->license));
        set(env, model, "credit", string(env, m->credit));
        set(env, model, "source", string(env, m->source));
        set(env, model, "downloadSize", number(env, (double)m->download_size));
        napi_set_element(env, out, (uint32_t)i, model);
    }
    return out;
}

NAPI_MODULE_INIT() {
    if (vm_abi_version() != VM_ABI_VERSION) return fail(env, VM_INTERNAL, "libvocal_mage has another ABI version");
#define FN(name, fn) {name, NULL, fn, NULL, NULL, NULL, napi_enumerable, NULL}
    const napi_property_descriptor properties[] = {
        FN("catalogue", js_catalogue),       FN("load", js_load),
        FN("detect", js_detect),             FN("transcribe", js_transcribe),
        FN("synthesize", js_synthesize),     FN("freeModel", js_free_model),
        FN("listen", js_listen),             FN("speak", js_speak),
        FN("clean", js_clean),               FN("fetch", js_fetch),
        FN("fetchDir", js_fetch_dir),        FN("push", js_push),
        FN("finish", js_finish),             FN("cancel", js_cancel),
        FN("next", js_next),                 FN("freeSession", js_free_session),
    };
    napi_define_properties(env, exports, sizeof properties / sizeof *properties, properties);
    set(env, exports, "abiVersion", number(env, vm_abi_version()));
    return exports;
}
