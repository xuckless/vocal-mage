/* Every function with NULL and bad arguments. Needs no models. */
#include "check.h"

/* A call that fails and says why. */
#define REJECTS(call)                  \
    do {                               \
        GIVES(VM_INVALID_ARGUMENT, call); \
        CHECK(*error.message != '\0'); \
    } while (0)

static void models(void) {
    vm_model *model = (vm_model *)&model; /* must be overwritten with NULL */
    vm_model_config good = {sizeof good, "no-such-model", "no-such-dir", 1};

    REJECTS(vm_model_load(NULL, NULL, &error));
    REJECTS(vm_model_load(&good, NULL, &error));
    REJECTS(vm_model_load(NULL, &model, &error));
    CHECK(model == NULL);
    REJECTS(vm_model_load(&good, &model, &error)); /* unknown id */

    vm_model_config bad = good;
    bad.struct_size = 0;
    REJECTS(vm_model_load(&bad, &model, &error));
    bad.struct_size = sizeof bad - 1;
    REJECTS(vm_model_load(&bad, &model, &error));
    bad = good;
    bad.id = NULL;
    REJECTS(vm_model_load(&bad, &model, &error));
    bad.id = "\xff\xfe";
    REJECTS(vm_model_load(&bad, &model, &error));
    CHECK(strstr(error.message, "UTF-8") != NULL);
    bad = good;
    bad.dir = NULL;
    REJECTS(vm_model_load(&bad, &model, &error));
    CHECK(strstr(error.message, "dir") != NULL);

    /* A config from a later version: the tail is not read. */
    struct {
        vm_model_config config;
        char tail[32];
    } later = {good, {0}};
    later.config.struct_size = sizeof later;
    REJECTS(vm_model_load(&later.config, &model, &error));
    CHECK(strstr(error.message, "no-such-model") != NULL);

    memset(later.tail, 1, sizeof later.tail); /* a field set that this version does not know */
    REJECTS(vm_model_load(&later.config, &model, &error));
    CHECK(strstr(error.message, "does not know") != NULL);
    bad = good;
    bad.threads = 0;
    REJECTS(vm_model_load(&bad, &model, &error));
    CHECK(strstr(error.message, "threads") != NULL);

    /* A known model in a folder that is not there fails, however far this build gets. */
    for (size_t i = 0; i < vm_catalogue_len(); i++) {
        vm_model_config missing = {sizeof missing, vm_catalogue_get(i)->id, "no-such-dir", 1};
        CHECK(vm_model_load(&missing, &model, &error) < 0);
        CHECK(model == NULL && *error.message != '\0');
    }
    vm_model_free(NULL);
}

static void sessions(void) {
    vm_session *session = (vm_session *)&session;
    vm_stt_config stt = {sizeof stt, "en", 16000, NULL, 0};
    vm_tts_config tts = {sizeof tts, "en", "reuben", 1};
    vm_clean_config clean = {sizeof clean, "en"};

    REJECTS(vm_stt_new(NULL, &stt, &session, &error));
    CHECK(session == NULL);
    REJECTS(vm_tts_new(NULL, &tts, &session, &error));
    REJECTS(vm_clean_new(NULL, &clean, &session, &error));
    REJECTS(vm_stt_new(NULL, NULL, NULL, &error));
    REJECTS(vm_tts_new(NULL, NULL, NULL, &error));
    REJECTS(vm_clean_new(NULL, NULL, NULL, &error));

    float f = 0;
    int16_t i = 0;
    REJECTS(vm_push_f32(NULL, &f, 1, &error));
    REJECTS(vm_push_f32(NULL, NULL, 0, &error));
    REJECTS(vm_push_i16(NULL, &i, 1, &error));
    REJECTS(vm_push_text(NULL, "a", 1, &error));
    REJECTS(vm_finish(NULL, &error));
    REJECTS(vm_cancel(NULL, &error));
    const vm_event *event = (const vm_event *)&event;
    REJECTS(vm_next(NULL, 0, &event, &error));
    CHECK(event == NULL);
    REJECTS(vm_next(NULL, -1, NULL, &error));
    vm_session_free(NULL);
}

static void one_call(void) {
    vm_result *result = (vm_result *)&result;
    vm_stt_config stt = {sizeof stt, "en", 16000, NULL, 0};
    vm_tts_config tts = {sizeof tts, "en", "reuben", 1};
    float f = 0;
    REJECTS(vm_transcribe(NULL, &stt, &f, 1, &result, &error));
    CHECK(result == NULL);
    REJECTS(vm_speak(NULL, &tts, "a", 1, &result, &error));
    REJECTS(vm_speak(NULL, NULL, NULL, 0, NULL, &error));
    vm_result_free(NULL);
}

static void fetching(void) {
    vm_session *session = (vm_session *)&session;
    vm_fetch_config good = {sizeof good, "abc", "cache", NULL};

    REJECTS(vm_fetch_new(NULL, &session, &error));
    CHECK(session == NULL);
    REJECTS(vm_fetch_new(&good, NULL, &error));
    CHECK(vm_fetch_new(&good, &session, &error) < 0); /* unknown id */
    CHECK(session == NULL && *error.message != '\0');

    vm_fetch_config bad = good;
    bad.struct_size = 0;
    REJECTS(vm_fetch_new(&bad, &session, &error));
    bad = good;
    bad.id = NULL;
    REJECTS(vm_fetch_new(&bad, &session, &error));
    bad = good;
    bad.cache_dir = NULL;
    REJECTS(vm_fetch_new(&bad, &session, &error));
    CHECK(strstr(error.message, "cache_dir") != NULL);
    bad.cache_dir = "\xff";
    REJECTS(vm_fetch_new(&bad, &session, &error));

    char path[64] = "untouched";
    size_t len = 0;
    const size_t want = strlen("cache/abc");
    REJECTS(vm_fetch_dir(NULL, path, sizeof path, &len, &error));
    REJECTS(vm_fetch_dir(&good, path, sizeof path, NULL, &error));
    REJECTS(vm_fetch_dir(&good, NULL, 0, &len, &error)); /* how to ask for the length */
    CHECK(len == want);
    len = 0;
    REJECTS(vm_fetch_dir(&good, path, want, &len, &error)); /* no room for the NUL */
    CHECK(len == want && strcmp(path, "untouched") == 0);
    GIVES(VM_OK, vm_fetch_dir(&good, path, want + 1, &len, &error));
    CHECK(len == want && strcmp(path, "cache/abc") == 0);
}

static void detecting(void) {
    char language[8];
    float probability;
    float pcm = 0;
    REJECTS(vm_detect_language(NULL, &pcm, 1, 16000, NULL, 0, language, sizeof language, &probability, &error));
    REJECTS(vm_detect_language(NULL, NULL, 0, 0, NULL, 0, NULL, 0, NULL, &error));
    REJECTS(vm_detect_language(NULL, &pcm, 1, 16000, NULL, 0, language, 0, &probability, &error));
    REJECTS(vm_detect_language(NULL, &pcm, 1, 16000, NULL, 0, language, sizeof language, NULL, &error));
}

int main(void) {
    CHECK(vm_abi_version() == VM_ABI_VERSION);
    /* Nowhere to say why. */
    CHECK(vm_finish(NULL, NULL) == VM_INVALID_ARGUMENT);
    models();
    sessions();
    one_call();
    fetching();
    detecting();
    CHECK(vm_catalogue_get(vm_catalogue_len()) == NULL);
    CHECK(vm_catalogue_get((size_t)-1) == NULL);
    return 0;
}
