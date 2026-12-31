/* A voice conversation: speak, listen to what was said, then talk over a reply and interrupt it.
 *
 *     voice_loop MODELS_DIR
 *
 * MODELS_DIR holds one folder per model id, as vm_fetch_new leaves them. */
#include "check.h"

#include <ctype.h>
#include <math.h>
#include <time.h>

#define SENTENCE "The weather is nice today, so we are going for a walk in the park."
#define REPLY                                                                                                   \
    "That sounds lovely. While you are out walking, remember to take some water with you, and perhaps a light " \
    "jacket, because the evening can turn cold quickly. I will keep your messages until you come back."
#define WAIT_MS 60000
#define MAX_WORD_ERROR_RATE 0.2
#define MAX_CANCEL_MS 500.0

typedef struct {
    float *samples;
    size_t len;
    uint32_t rate;
} audio;

static double now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec * 1e3 + (double)t.tv_nsec / 1e6;
}

static vm_model *load(const char *models, const char *id) {
    char dir[4096];
    CHECK((size_t)snprintf(dir, sizeof dir, "%s/%s", models, id) < sizeof dir);
    vm_model_config config = {sizeof config, id, dir, 4};
    vm_model *model = NULL;
    GIVES(VM_OK, vm_model_load(&config, &model, &error));
    return model;
}

static vm_session *listener(const vm_model *stt, uint32_t rate) {
    const char *context[] = {"walk", "park"};
    vm_stt_config config = {sizeof config, "en", rate, context, 2};
    vm_session *session = NULL;
    GIVES(VM_OK, vm_stt_new(stt, &config, &session, &error));
    return session;
}

static vm_session *speaker(const vm_model *tts, const char *text) {
    vm_tts_config config = {sizeof config, "en", "reuben", 1};
    vm_session *session = NULL;
    GIVES(VM_OK, vm_tts_new(tts, &config, &session, &error));
    /* In pieces, as an LLM would send it. */
    for (size_t at = 0, len = strlen(text); at < len; at += 7)
        GIVES(VM_OK, vm_push_text(session, text + at, len - at < 7 ? len - at : 7, &error));
    GIVES(VM_OK, vm_finish(session, &error));
    return session;
}

static const vm_event *read_event(vm_session *session) {
    const vm_event *event = NULL;
    GIVES(VM_OK, vm_next(session, WAIT_MS, &event, &error));
    return event;
}

static audio speak(const vm_model *tts, const char *text) {
    vm_session *session = speaker(tts, text);
    audio out = {NULL, 0, 0};
    const vm_event *event;
    while ((event = read_event(session))->type == VM_EVENT_AUDIO) {
        out.samples = realloc(out.samples, (out.len + event->samples_len) * sizeof *out.samples);
        CHECK(out.samples != NULL);
        memcpy(out.samples + out.len, event->samples, event->samples_len * sizeof *out.samples);
        out.len += event->samples_len;
        out.rate = event->sample_rate;
    }
    CHECK(event->type == VM_EVENT_DONE);
    CHECK(out.rate > 0 && out.len > out.rate); /* more than a second */
    const vm_event *after = NULL;
    GIVES(VM_END, vm_next(session, 0, &after, &error));
    CHECK(after == NULL);
    vm_session_free(session);
    return out;
}

/* Lower-case words of letters and digits, split at everything else but apostrophes. */
static size_t split(const char *text, char words[][32], size_t max) {
    size_t count = 0, len = 0;
    for (const char *c = text;; c++) {
        if (isalnum((unsigned char)*c)) {
            if (len < 31 && count < max) words[count][len++] = (char)tolower((unsigned char)*c);
        } else if (*c != '\'' && len > 0) {
            words[count++][len] = '\0';
            len = 0;
        }
        if (*c == '\0') return count;
    }
}

static double word_error_rate(const char *want, const char *got) {
    enum { MAX = 64 };
    char a[MAX][32], b[MAX][32];
    const size_t n = split(want, a, MAX), m = split(got, b, MAX);
    size_t row[MAX + 1];
    for (size_t j = 0; j <= m; j++) row[j] = j;
    for (size_t i = 1; i <= n; i++) {
        size_t diagonal = row[0];
        row[0] = i;
        for (size_t j = 1; j <= m; j++) {
            size_t best = diagonal + (strcmp(a[i - 1], b[j - 1]) != 0);
            if (row[j] + 1 < best) best = row[j] + 1;
            if (row[j - 1] + 1 < best) best = row[j - 1] + 1;
            diagonal = row[j];
            row[j] = best;
        }
    }
    return (double)row[m] / (double)n;
}

/* Push in 20 ms chunks, as a microphone would, waiting out a full queue. */
static void push(vm_session *session, const float *pcm, size_t len, uint32_t rate) {
    for (size_t at = 0, chunk = rate / 50; at < len; at += chunk) {
        const size_t n = len - at < chunk ? len - at : chunk;
        vm_status status;
        while ((status = vm_push_f32(session, pcm + at, n, &error)) == VM_WOULD_BLOCK) {
            const struct timespec pause = {0, 1000000};
            nanosleep(&pause, NULL);
        }
        GIVES(VM_OK, status);
    }
}

static void listen_to(const vm_model *stt, const audio *said) {
    vm_session *session = listener(stt, said->rate);
    push(session, said->samples, said->len, said->rate);
    float *silence = calloc(said->rate, 2 * sizeof *silence);
    CHECK(silence != NULL);
    push(session, silence, 2 * (size_t)said->rate, said->rate);
    free(silence);
    GIVES(VM_OK, vm_finish(session, &error));
    GIVES(VM_INVALID_STATE, vm_push_f32(session, said->samples, 1, &error));

    char heard[1024] = "";
    int started = 0, ended = 0;
    const vm_event *event;
    while ((event = read_event(session))->type != VM_EVENT_DONE) {
        CHECK(event->type != VM_EVENT_ERROR && event->type != VM_EVENT_CANCELLED);
        started |= event->type == VM_EVENT_SPEECH_START;
        ended |= event->type == VM_EVENT_END_OF_TURN;
        if (event->type != VM_EVENT_COMMIT) continue;
        for (size_t i = 0; i < event->words_len; i++) {
            const size_t used = strlen(heard);
            CHECK(event->words[i].start >= 0 && event->words[i].end >= event->words[i].start);
            snprintf(heard + used, sizeof heard - used, "%s%s", event->words[i].join ? "" : " ", event->words[i].text);
        }
    }
    const double wrong = word_error_rate(SENTENCE, heard);
    printf("heard:%s\nword error rate: %.2f\n", heard, wrong);
    CHECK(started && ended);
    CHECK(wrong <= MAX_WORD_ERROR_RATE);
    vm_session_free(session);
}

/* The user starts talking while a reply plays: speech_start cancels it. */
static void interrupt(const vm_model *stt, const vm_model *tts, const audio *said) {
    vm_session *reply = speaker(tts, REPLY);
    CHECK(read_event(reply)->type == VM_EVENT_AUDIO);

    vm_session *mic = listener(stt, said->rate);
    int16_t *pcm = malloc(said->len * sizeof *pcm);
    CHECK(pcm != NULL);
    for (size_t i = 0; i < said->len; i++) pcm[i] = (int16_t)(fmaxf(-1, fminf(1, said->samples[i])) * 32767);
    GIVES(VM_OK, vm_push_i16(mic, pcm, said->len, &error));
    free(pcm);
    while (read_event(mic)->type != VM_EVENT_SPEECH_START) {
    }

    const double cancelled_at = now_ms();
    GIVES(VM_OK, vm_cancel(reply, &error));
    /* Unread audio is discarded: the next event is the last. */
    CHECK(read_event(reply)->type == VM_EVENT_CANCELLED);
    const double took = now_ms() - cancelled_at;
    printf("cancel to the last event: %.1f ms\n", took);
    CHECK(took <= MAX_CANCEL_MS);
    const vm_event *after = NULL;
    GIVES(VM_END, vm_next(reply, -1, &after, &error));
    GIVES(VM_INVALID_STATE, vm_push_text(reply, "more", 4, &error));
    vm_session_free(reply);
    vm_session_free(mic); /* still listening */
}

static void bad_samples(const vm_model *stt) {
    vm_session *session = listener(stt, 16000);
    float pcm[3] = {0, NAN, 0};
    GIVES(VM_INVALID_ARGUMENT, vm_push_f32(session, pcm, 3, &error));
    pcm[1] = INFINITY;
    GIVES(VM_INVALID_ARGUMENT, vm_push_f32(session, pcm, 3, &error));
    pcm[1] = -1.5F;
    GIVES(VM_OK, vm_push_f32(session, pcm, 3, &error));
    GIVES(VM_OK, vm_finish(session, &error));
    const vm_event *event = read_event(session);
    CHECK(event->type == VM_EVENT_WARNING && event->warning == VM_WARNING_CLIPPED_INPUT);
    CHECK(strstr(event->text, "1.5") != NULL);
    vm_session_free(session);
}

/* The library as two functions. */
static void one_call(const vm_model *stt, const vm_model *tts) {
    const char text[] = SENTENCE " ***.";
    vm_tts_config say = {sizeof say, "en", "reuben", 1};
    vm_result *speech = NULL, *heard = NULL, *none = (vm_result *)&none;
    GIVES(VM_OK, vm_speak(tts, &say, text, strlen(text), &speech, &error));
    CHECK(speech->samples_len > speech->sample_rate && speech->words_len == 0);
    CHECK(speech->warnings_len == 1 && speech->warnings[0].code == VM_WARNING_SKIPPED_TEXT);
    CHECK(strstr(speech->warnings[0].message, "***") != NULL);
    GIVES(VM_INVALID_ARGUMENT, vm_speak(tts, &say, "***", 3, &none, &error));
    CHECK(none == NULL);

    vm_stt_config listen = {sizeof listen, "en", speech->sample_rate, NULL, 0};
    GIVES(VM_OK, vm_transcribe(stt, &listen, speech->samples, speech->samples_len, &heard, &error));
    char words[1024] = "";
    for (size_t i = 0; i < heard->words_len; i++) {
        const size_t used = strlen(words);
        snprintf(words + used, sizeof words - used, "%s%s", heard->words[i].join ? "" : " ", heard->words[i].text);
    }
    printf("transcribed:%s\n", words);
    CHECK(heard->samples_len == 0 && word_error_rate(SENTENCE, words) <= MAX_WORD_ERROR_RATE);
    vm_result_free(heard);
    vm_result_free(speech);
}

static void refused(const vm_model *stt, const vm_model *tts) {
    vm_session *session = NULL;
    vm_stt_config listen = {sizeof listen, "en", 16000, NULL, 0};
    vm_tts_config say = {sizeof say, "en", "reuben", 1};

    GIVES(VM_UNSUPPORTED, vm_stt_new(tts, &listen, &session, &error));
    GIVES(VM_UNSUPPORTED, vm_tts_new(stt, &say, &session, &error));
    listen.sample_rate = 0;
    CHECK(vm_stt_new(stt, &listen, &session, &error) < 0 && session == NULL);
    listen.sample_rate = 16000;
    listen.context_len = 1; /* with no context */
    GIVES(VM_INVALID_ARGUMENT, vm_stt_new(stt, &listen, &session, &error));
    listen.context_len = 0;
    listen.language = NULL;
    GIVES(VM_INVALID_ARGUMENT, vm_stt_new(stt, &listen, &session, &error));
    say.voice = "no-such-voice";
    CHECK(vm_tts_new(tts, &say, &session, &error) < 0 && session == NULL);
    say.voice = NULL; /* there is no default */
    GIVES(VM_INVALID_ARGUMENT, vm_tts_new(tts, &say, &session, &error));
    say.voice = "reuben";
    say.struct_size = 0;
    GIVES(VM_INVALID_ARGUMENT, vm_tts_new(tts, &say, &session, &error));
    GIVES(VM_INVALID_ARGUMENT, vm_tts_new(tts, NULL, &session, &error));
    CHECK(session == NULL);
}

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "usage: %s MODELS_DIR\n", argv[0]);
        return 2;
    }
    vm_model *stt = load(argv[1], "tinyasr-en-es-it-pt");
    vm_model *tts = load(argv[1], "phonon-31m-en");
    refused(stt, tts);

    audio said = speak(tts, SENTENCE);
    one_call(stt, tts);
    listen_to(stt, &said);
    interrupt(stt, tts, &said);
    bad_samples(stt);

    /* Sessions keep their model alive. */
    vm_session *last = speaker(tts, "Goodbye.");
    vm_model_free(stt);
    vm_model_free(tts);
    CHECK(read_event(last)->type == VM_EVENT_AUDIO);
    vm_session_free(last); /* with events unread */
    free(said.samples);
    return 0;
}
