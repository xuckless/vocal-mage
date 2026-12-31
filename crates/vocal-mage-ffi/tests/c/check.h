/* What the C tests share. A failed check says where and why, then exits. */
#ifndef CHECK_H
#define CHECK_H

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vocal_mage.h>

/* What the last call had to say. */
static vm_error error;

#define CHECK(condition)                                                                              \
    do {                                                                                              \
        if (!(condition)) {                                                                           \
            fprintf(stderr, "%s:%d: failed: %s (%s)\n", __FILE__, __LINE__, #condition, error.message); \
            exit(1);                                                                                  \
        }                                                                                             \
    } while (0)

/* The call gives this status. */
#define GIVES(status, call)                                                                                  \
    do {                                                                                                     \
        vm_status got_ = (call);                                                                             \
        if (got_ != (status)) {                                                                              \
            fprintf(stderr, "%s:%d: %s gave %d, not %s (%s)\n", __FILE__, __LINE__, #call, (int)got_, #status, \
                    error.message);                                                                        \
            exit(1);                                                                                         \
        }                                                                                                    \
    } while (0)

#endif
