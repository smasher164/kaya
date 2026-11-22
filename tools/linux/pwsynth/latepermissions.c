/*
 * LD_PRELOADed by tools/linux/capture-leg.py into a guest whose camera portal
 * is the notification leg's: that portal restricts its camera remote 300 ms
 * late, after WirePlumber's write, on every run (docs/traps.md, the chat
 * call's camera link PipeWire refused).
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

#include <pipewire/pipewire.h>

struct pw_client *pw_core_get_client(struct pw_core *core)
{
    static struct pw_client *(*real)(struct pw_core *);
    if (real == NULL)
        real = (struct pw_client * (*)(struct pw_core *)) dlsym(RTLD_NEXT, "pw_core_get_client");
    char comm[32] = "";
    FILE *f = fopen("/proc/self/comm", "r");
    if (f != NULL) {
        if (fgets(comm, sizeof comm, f) == NULL)
            comm[0] = '\0';
        fclose(f);
    }
    if (strncmp(comm, "xdg-desktop-por", 15) == 0) {
        struct timespec wait = {0, 300000000L};
        nanosleep(&wait, NULL);
    }
    return real(core);
}
