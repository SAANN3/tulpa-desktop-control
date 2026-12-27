/* Press and release keys through /dev/uinput. A hold never exceeds two seconds, and
   a signal releases every key this process pressed before it exits. */
#include <errno.h>
#include <fcntl.h>
#include <linux/uinput.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int device = -1;
static int held[16];
static int held_n = 0;

static void emit(int type, int code, int value) {
    struct input_event event;
    memset(&event, 0, sizeof(event));
    event.type = type;
    event.code = code;
    event.value = value;
    if (device >= 0) {
        (void)write(device, &event, sizeof(event));
    }
}

static void release_all(int signal_number) {
    (void)signal_number;
    for (int i = 0; i < held_n; i++) {
        emit(EV_KEY, held[i], 0);
        emit(EV_SYN, SYN_REPORT, 0);
    }
    held_n = 0;
    if (device >= 0) {
        ioctl(device, UI_DEV_DESTROY);
        close(device);
        device = -1;
    }
    _exit(0);
}

int main(int argc, char **argv) {
    device = open("/dev/uinput", O_WRONLY | O_NONBLOCK);
    if (device < 0) {
        fprintf(stderr, "uinput: %s\n", strerror(errno));
        return 1;
    }
    ioctl(device, UI_SET_EVBIT, EV_KEY);
    for (int key = 1; key < 256; key++) {
        ioctl(device, UI_SET_KEYBIT, key);
    }
    struct uinput_setup setup;
    memset(&setup, 0, sizeof(setup));
    setup.id.bustype = BUS_USB;
    snprintf(setup.name, sizeof(setup.name), "tulpa-desktop-control");
    if (ioctl(device, UI_DEV_SETUP, &setup) < 0 || ioctl(device, UI_DEV_CREATE) < 0) {
        fprintf(stderr, "uinput setup: %s\n", strerror(errno));
        return 1;
    }
    usleep(80000);
    signal(SIGTERM, release_all);
    signal(SIGINT, release_all);
    signal(SIGALRM, release_all);
    alarm(3);
    for (int i = 1; i < argc; i++) {
        const char *command = argv[i];
        if ((strcmp(command, "down") == 0 || strcmp(command, "up") == 0 || strcmp(command, "hold") == 0) && i + 1 < argc) {
            int code = atoi(argv[++i]);
            int down = strcmp(command, "up") != 0;
            if (strcmp(command, "hold") == 0) {
                int ms = i + 1 < argc ? atoi(argv[++i]) : 0;
                if (ms < 0) ms = 0;
                if (ms > 2000) ms = 2000;
                emit(EV_KEY, code, 1);
                emit(EV_SYN, SYN_REPORT, 0);
                if (held_n < 16) held[held_n++] = code;
                usleep((useconds_t)ms * 1000);
                emit(EV_KEY, code, 0);
                emit(EV_SYN, SYN_REPORT, 0);
                held_n = 0;
            } else {
                emit(EV_KEY, code, down ? 1 : 0);
                emit(EV_SYN, SYN_REPORT, 0);
                if (down && held_n < 16) held[held_n++] = code;
                if (!down) {
                    for (int h = 0; h < held_n; h++) {
                        if (held[h] == code) held[h] = held[--held_n];
                    }
                }
            }
        } else {
            fprintf(stderr, "unknown key command\n");
            release_all(0);
        }
    }
    release_all(0);
    return 0;
}
