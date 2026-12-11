/*
 * SPIKE CODE ONLY — validates HotSpot 25 DestroyJavaVM behavior against
 * daemon vs non-daemon mod threads blocked in Semaphore.acquireUninterruptibly()
 * for docs/hotspot/threads.md.
 */

#include <jni.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static double now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1e6;
}

struct destroy_arg {
    JavaVM *vm;
    volatile int done;
    double elapsed_ms;
};

static void *destroy_worker(void *raw) {
    struct destroy_arg *arg = (struct destroy_arg *)raw;
    double t0 = now_ms();
    (*arg->vm)->DestroyJavaVM(arg->vm);
    arg->elapsed_ms = now_ms() - t0;
    arg->done = 1;
    return NULL;
}

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "usage: %s <classpath> <daemon|nondaemon>\n", argv[0]);
        return 2;
    }
    int force_daemon = strcmp(argv[2], "daemon") == 0;
    char cp_opt[1024];
    snprintf(cp_opt, sizeof(cp_opt), "-Djava.class.path=%s", argv[1]);

    JavaVMOption opts[2];
    opts[0].optionString = cp_opt;
    opts[1].optionString = "-Xrs";

    JavaVMInitArgs vm_args;
    memset(&vm_args, 0, sizeof(vm_args));
    vm_args.version = JNI_VERSION_21;
    vm_args.nOptions = 2;
    vm_args.options = opts;
    vm_args.ignoreUnrecognized = JNI_FALSE;

    JavaVM *vm = NULL;
    JNIEnv *env = NULL;
    if (JNI_CreateJavaVM(&vm, (void **)&env, &vm_args) != JNI_OK) {
        fprintf(stderr, "JNI_CreateJavaVM failed\n");
        return 1;
    }

    jclass cls = (*env)->FindClass(env, "ThreadSemanticsSpike");
    jmethodID mid = cls ? (*env)->GetStaticMethodID(env, cls, "spawnParkedWorker", "(Z)V") : NULL;
    if (!cls || !mid) {
        fprintf(stderr, "Failed to find ThreadSemanticsSpike.spawnParkedWorker\n");
        return 1;
    }
    (*env)->CallStaticVoidMethod(env, cls, mid, force_daemon ? JNI_TRUE : JNI_FALSE);
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionDescribe(env);
        return 1;
    }

    /* Detach main thread as Decaf does before spawning decaf-vm-shutdown. */
    (*vm)->DetachCurrentThread(vm);

    struct destroy_arg arg = { .vm = vm, .done = 0, .elapsed_ms = 0.0 };
    pthread_t tid;
    pthread_create(&tid, NULL, destroy_worker, &arg);

    /* Wait up to 1000 ms (shorter than Decaf's 5 s Vm::destroy deadline). */
    for (int i = 0; i < 100 && !arg.done; i++) {
        usleep(10000);
    }

    if (arg.done) {
        pthread_join(tid, NULL);
        printf("mode=%s result=DESTROYED elapsed_ms=%.2f\n", argv[2], arg.elapsed_ms);
        return 0;
    } else {
        printf("mode=%s result=TIMEOUT_BLOCKED_AT_1000MS\n", argv[2]);
        fflush(stdout);
        _exit(0);
    }
}
