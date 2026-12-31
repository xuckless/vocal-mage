/* Every function with NULL and bad arguments. Needs no models. */
#include "check.h"

/* A call that fails and says why. */
#define REJECTS(call)                  \
    do {                               \
        GIVES(VM_INVALID_ARGUMENT, call); \
        CHECK(*vm_last_error() != '\0'); \
    } while (0)

static void models(void) {
    vm_model *model = (vm_model *)&model; /* must be overwritten with NULL */
    vm_model_config good = {sizeof good, "no-such-model", "no-such-dir"};

    REJECTS(vm_model_load(NULL, NULL));
    REJECTS(vm_model_load(&good, NULL));
    REJECTS(vm_model_load(NULL, &model));
    CHECK(model == NULL);
    REJECTS(vm_model_load(&good, &model)); /* unknown id */

    vm_model_config bad = good;
    bad.struct_size = 0;
    REJECTS(vm_model_load(&bad, &model));
    bad.struct_size = sizeof bad - 1;
    REJECTS(vm_model_load(&bad, &model));
    bad = good;
    bad.id = NULL;
    REJECTS(vm_model_load(&bad, &model));
    bad.id = "\xff\xfe";
    REJECTS(vm_model_load(&bad, &model));
    CHECK(strstr(vm_last_error(), "UTF-8") != NULL);
    bad = good;
    bad.dir = NULL;
    REJECTS(vm_model_load(&bad, &model));
    CHECK(strstr(vm_last_error(), "dir") != NULL);

    /* A config from a later version: the tail is not read. */
    struct {
        vm_model_config config;
        char tail[32];
    } later = {good, {0}};
    later.config.struct_size = sizeof later;
    REJECTS(vm_model_load(&later.config, &model));
    CHECK(strstr(vm_last_error(), "no-such-model") != NULL);

    /* A known model in a folder that is not there fails, however far this build gets. */
    for (size_t i = 0; i < vm_catalogue_len(); i++) {
        vm_model_config missing = {sizeof missing, vm_catalogue_get(i)->id, "no-such-dir"};
        CHECK(vm_model_load(&missing, &model) < 0);
        CHECK(model == NULL && *vm_last_error() != '\0');
    }
    vm_model_free(NULL);
}

static void sessions(void) {
    vm_session *session = (vm_session *)&session;
    vm_stt_config stt = {sizeof stt, "en", 16000, NULL, 0};
    vm_tts_config tts = {sizeof tts, "en", NULL};
    vm_clean_config clean = {sizeof clean, "en"};

    REJECTS(vm_stt_new(NULL, &stt, &session));
    CHECK(session == NULL);
    REJECTS(vm_tts_new(NULL, &tts, &session));
    REJECTS(vm_clean_new(NULL, &clean, &session));
    REJECTS(vm_stt_new(NULL, NULL, NULL));
    REJECTS(vm_tts_new(NULL, NULL, NULL));
    REJECTS(vm_clean_new(NULL, NULL, NULL));

    float f = 0;
    int16_t i = 0;
    REJECTS(vm_push_f32(NULL, &f, 1));
    REJECTS(vm_push_f32(NULL, NULL, 0));
    REJECTS(vm_push_i16(NULL, &i, 1));
    REJECTS(vm_push_text(NULL, "a", 1));
    REJECTS(vm_finish(NULL));
    REJECTS(vm_cancel(NULL));
    const vm_event *event = (const vm_event *)&event;
    REJECTS(vm_next(NULL, 0, &event));
    CHECK(event == NULL);
    REJECTS(vm_next(NULL, -1, NULL));
    vm_session_free(NULL);
}

static void fetching(void) {
    vm_session *session = (vm_session *)&session;
    vm_fetch_config good = {sizeof good, "abc", "cache"};

    REJECTS(vm_fetch_new(NULL, &session));
    CHECK(session == NULL);
    REJECTS(vm_fetch_new(&good, NULL));
    CHECK(vm_fetch_new(&good, &session) < 0); /* unknown id */
    CHECK(session == NULL && *vm_last_error() != '\0');

    vm_fetch_config bad = good;
    bad.struct_size = 0;
    REJECTS(vm_fetch_new(&bad, &session));
    bad = good;
    bad.id = NULL;
    REJECTS(vm_fetch_new(&bad, &session));
    bad = good;
    bad.cache_dir = "\xff";
    REJECTS(vm_fetch_new(&bad, &session));

    char path[64] = "untouched";
    size_t len = 0;
    const size_t want = strlen("cache/abc");
    REJECTS(vm_fetch_dir(NULL, path, sizeof path, &len));
    REJECTS(vm_fetch_dir(&good, path, sizeof path, NULL));
    REJECTS(vm_fetch_dir(&good, NULL, 0, &len)); /* how to ask for the length */
    CHECK(len == want);
    len = 0;
    REJECTS(vm_fetch_dir(&good, path, want, &len)); /* no room for the NUL */
    CHECK(len == want && strcmp(path, "untouched") == 0);
    GIVES(VM_OK, vm_fetch_dir(&good, path, want + 1, &len));
    CHECK(len == want && strcmp(path, "cache/abc") == 0);
}

static void detecting(void) {
    char language[8];
    float probability;
    float pcm = 0;
    REJECTS(vm_detect_language(NULL, &pcm, 1, 16000, NULL, 0, language, sizeof language, &probability));
    REJECTS(vm_detect_language(NULL, NULL, 0, 0, NULL, 0, NULL, 0, NULL));
    REJECTS(vm_detect_language(NULL, &pcm, 1, 16000, NULL, 0, language, 0, &probability));
    REJECTS(vm_detect_language(NULL, &pcm, 1, 16000, NULL, 0, language, sizeof language, NULL));
}

int main(void) {
    CHECK(vm_abi_version() == VM_ABI_VERSION);
    CHECK(vm_last_error() != NULL && *vm_last_error() == '\0');
    models();
    sessions();
    fetching();
    detecting();
    CHECK(vm_catalogue_get(vm_catalogue_len()) == NULL);
    CHECK(vm_catalogue_get((size_t)-1) == NULL);
    return 0;
}
