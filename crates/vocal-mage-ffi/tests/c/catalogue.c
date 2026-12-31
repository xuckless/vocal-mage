/* Walk the catalogue the way a model picker would. Needs no models. */
#include "check.h"

/* Reads the whole string, so that the sanitizer sees a bad pointer. */
static void text(const char *s) {
    CHECK(s != NULL && strlen(s) > 0);
}

static void texts(const char *const *list, size_t len) {
    for (size_t i = 0; i < len; i++) text(list[i]);
}

int main(void) {
    const size_t len = vm_catalogue_len();
    CHECK(len > 0);
    for (size_t i = 0; i < len; i++) {
        const vm_model_info *info = vm_catalogue_get(i);
        CHECK(info != NULL && info == vm_catalogue_get(i));
        text(info->id);
        text(info->name);
        text(info->license);
        text(info->credit);
        text(info->source);
        CHECK(info->job >= VM_JOB_LISTEN && info->job <= VM_JOB_CLEAN);
        CHECK((info->capabilities & ~(uint32_t)(VM_CAP_PARTIALS | VM_CAP_END_OF_TURN_PROBABILITY | VM_CAP_CONTEXT)) == 0);
        CHECK(info->languages_len > 0);
        texts(info->languages, info->languages_len);
        texts(info->tested_languages, info->tested_languages_len);
        for (size_t v = 0; v < info->voices_len; v++) {
            const vm_voice *voice = &info->voices[v];
            text(voice->id);
            text(voice->name);
            text(voice->language);
            text(voice->license);
            text(voice->credit);
        }
        CHECK(info->download_size > 0);
    }
    CHECK(vm_catalogue_get(len) == NULL);
    printf("%zu models\n", len);
    return 0;
}
