/* A session's whole life: waiting, cancelled, freed and failed. Downloads are the sessions that need no model files,
 * and no network is needed either: the proxy set here refuses every connection.
 *
 *     session CACHE_DIR
 */
#include "check.h"

#include <errno.h>
#include <fcntl.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <unistd.h>

#define WAIT_MS 60000

static vm_session *download(const vm_fetch_config *config) {
    vm_session *session = NULL;
    GIVES(VM_OK, vm_fetch_new(config, &session));
    return session;
}

static void ended(vm_session *session) {
    const vm_event *event = (const vm_event *)&event;
    GIVES(VM_END, vm_next(session, -1, &event));
    CHECK(event == NULL);
}

int main(int argc, char **argv) {
    CHECK(argc == 2);
    CHECK(setenv("ALL_PROXY", "http://127.0.0.1:1", 1) == 0);
    CHECK(unsetenv("NO_PROXY") == 0 && unsetenv("no_proxy") == 0);
    const vm_model_info *info = vm_catalogue_get(0);
    CHECK(info != NULL);
    const vm_fetch_config config = {sizeof config, info->id, argv[1]};

    /* A download waits while someone else holds the model's folder, for as long as this test likes. */
    char path[4096];
    size_t len = 0;
    GIVES(VM_OK, vm_fetch_dir(&config, path, sizeof path - sizeof "/.lock", &len));
    CHECK(mkdir(argv[1], 0700) == 0 || errno == EEXIST);
    CHECK(mkdir(path, 0700) == 0 || errno == EEXIST);
    strcat(path, "/.lock");
    const int lock = open(path, O_WRONLY | O_CREAT, 0600);
    CHECK(lock >= 0 && flock(lock, LOCK_EX) == 0);

    vm_session *session = download(&config);
    const vm_event *event = (const vm_event *)&event;
    GIVES(VM_TIMEOUT, vm_next(session, 0, &event));
    CHECK(event == NULL);
    GIVES(VM_INVALID_ARGUMENT, vm_push_text(session, "a", 1)); /* takes no input */
    GIVES(VM_OK, vm_finish(session));
    GIVES(VM_TIMEOUT, vm_next(session, 20, &event));
    GIVES(VM_OK, vm_cancel(session));
    GIVES(VM_OK, vm_next(session, WAIT_MS, &event));
    CHECK(event->type == VM_EVENT_CANCELLED);
    ended(session);
    GIVES(VM_OK, vm_cancel(session)); /* a no-op by now */
    vm_session_free(session);

    vm_session_free(download(&config)); /* still waiting */

    CHECK(close(lock) == 0);
    session = download(&config);
    do {
        GIVES(VM_OK, vm_next(session, WAIT_MS, &event));
    } while (event->type == VM_EVENT_PROGRESS);
    CHECK(event->type == VM_EVENT_ERROR && event->code == VM_NETWORK_ERROR);
    /* Borrowed until the next vm_next or free: other calls leave it alone, and the sanitizer would see if not. */
    GIVES(VM_OK, vm_cancel(session));
    GIVES(VM_INVALID_ARGUMENT, vm_push_text(session, "a", 1));
    CHECK(strstr(event->text, "https://") != NULL);
    ended(session);
    vm_session_free(session);
    return 0;
}
