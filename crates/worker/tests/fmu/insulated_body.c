/*
 * A deterministic FMI 3 Co-Simulation model for the FMI host's tests (Ailuros FMI): an insulated
 * body of heat capacity C (J/K) receiving a power P (W), so dT/dt = P / C, integrated exactly over
 * each step because P is held constant across it.
 *
 * Variables (value references):
 *   0 time         independent
 *   1 power        input, W, start 0
 *   2 temperature  output, K, start 300
 *   3 capacity     parameter, J/K, start 10
 *   4 event_time   parameter, s, start -1 (none): a step that would cross it ends there, early,
 *                  with an event, once — when the importer allows early return
 *   5 crash        input, start 0: a step taken with it at 1 or more aborts the process, which is
 *                  how the tests lose a worker
 *
 * It declares canGetAndSetFMUState and canSerializeFMUState; a state is a plain copy of the
 * variables. Only the C library is used, so the confined worker loads it with nothing else mapped.
 * The FMI 3 types are written out here instead of including the standard's headers.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef int fmi3Status;
typedef void (*fmi3LogMessageCallback)(void *environment, fmi3Status status,
                                       const char *category, const char *message);

#define OK 0
#define ERROR 3
#define TOKEN "{lince-insulated-body-1}"

typedef struct {
    double time;
    double power;
    double temperature;
    double capacity;
    double event_time;
    double crash;
    int initializing;
    int tripped;
} State;

typedef struct {
    State s;
    bool early_return_allowed;
    fmi3LogMessageCallback log;
    void *environment;
} Model;

static void say(Model *m, fmi3Status status, const char *message) {
    if (m->log != NULL) {
        m->log(m->environment, status, status == OK ? "logAll" : "logStatusError", message);
    }
}

const char *fmi3GetVersion(void) { return "3.0"; }

void *fmi3InstantiateCoSimulation(const char *name, const char *token, const char *resources,
                                  bool visible, bool logging, bool event_mode_used,
                                  bool early_return_allowed, const uint32_t *required,
                                  size_t n_required, void *environment,
                                  fmi3LogMessageCallback log, void *intermediate_update) {
    (void)name; (void)resources; (void)visible; (void)logging; (void)required;
    (void)n_required; (void)intermediate_update;
    if (token == NULL || strcmp(token, TOKEN) != 0) {
        if (log != NULL) log(environment, ERROR, "logStatusError", "wrong instantiation token");
        return NULL;
    }
    if (event_mode_used) return NULL;
    Model *m = calloc(1, sizeof(Model));
    if (m == NULL) return NULL;
    m->s.time = 0.0;
    m->s.power = 0.0;
    m->s.temperature = 300.0;
    m->s.capacity = 10.0;
    m->s.event_time = -1.0;
    m->s.crash = 0.0;
    m->early_return_allowed = early_return_allowed;
    m->log = log;
    m->environment = environment;
    say(m, OK, "instantiated");
    return m;
}

void fmi3FreeInstance(void *instance) { free(instance); }

fmi3Status fmi3EnterInitializationMode(void *instance, bool tolerance_defined, double tolerance,
                                       double start, bool stop_defined, double stop) {
    (void)tolerance_defined; (void)tolerance; (void)stop_defined; (void)stop;
    Model *m = instance;
    m->s.time = start;
    m->s.initializing = 1;
    return OK;
}

fmi3Status fmi3ExitInitializationMode(void *instance) {
    ((Model *)instance)->s.initializing = 0;
    return OK;
}

fmi3Status fmi3Terminate(void *instance) {
    (void)instance;
    return OK;
}

static double *slot(Model *m, uint32_t reference) {
    switch (reference) {
    case 0: return &m->s.time;
    case 1: return &m->s.power;
    case 2: return &m->s.temperature;
    case 3: return &m->s.capacity;
    case 4: return &m->s.event_time;
    case 5: return &m->s.crash;
    default: return NULL;
    }
}

fmi3Status fmi3GetFloat64(void *instance, const uint32_t references[], size_t n_references,
                          double values[], size_t n_values) {
    Model *m = instance;
    if (n_references != n_values) return ERROR;
    for (size_t k = 0; k < n_references; k++) {
        double *p = slot(m, references[k]);
        if (p == NULL) return ERROR;
        values[k] = *p;
    }
    return OK;
}

fmi3Status fmi3SetFloat64(void *instance, const uint32_t references[], size_t n_references,
                          const double values[], size_t n_values) {
    Model *m = instance;
    if (n_references != n_values) return ERROR;
    for (size_t k = 0; k < n_references; k++) {
        uint32_t r = references[k];
        /* Inputs at any time, parameters only while initializing, never the time or an output. */
        bool settable = r == 1 || r == 5 || ((r == 3 || r == 4) && m->s.initializing);
        if (!settable) {
            say(m, ERROR, "this variable cannot be set now");
            return ERROR;
        }
        *slot(m, r) = values[k];
    }
    return OK;
}

fmi3Status fmi3DoStep(void *instance, double at, double step, bool no_set_prior,
                      bool *event_handling_needed, bool *terminate, bool *early_return,
                      double *last_successful_time) {
    (void)no_set_prior;
    Model *m = instance;
    *event_handling_needed = false;
    *terminate = false;
    *early_return = false;
    double slack = 1e-9 * (at > 1.0 ? at : 1.0);
    if (at - m->s.time > slack || m->s.time - at > slack || !(step > 0.0)) {
        say(m, ERROR, "the step does not start where the model stands");
        return ERROR;
    }
    if (m->s.crash >= 1.0) abort();
    double end = at + step;
    double event = m->s.event_time;
    if (m->early_return_allowed && !m->s.tripped && event > at && event < end) {
        end = event;
        *early_return = true;
        /* The host did not negotiate event mode. The transition is internal. */
        m->s.tripped = 1;
    }
    m->s.temperature += m->s.power * (end - at) / m->s.capacity;
    m->s.time = end;
    *last_successful_time = end;
    return OK;
}

fmi3Status fmi3GetFMUState(void *instance, void **state) {
    State *copy = *state != NULL ? *state : malloc(sizeof(State));
    if (copy == NULL) return ERROR;
    *copy = ((Model *)instance)->s;
    *state = copy;
    return OK;
}

fmi3Status fmi3SetFMUState(void *instance, void *state) {
    if (state == NULL) return ERROR;
    ((Model *)instance)->s = *(State *)state;
    return OK;
}

fmi3Status fmi3FreeFMUState(void *instance, void **state) {
    (void)instance;
    if (state != NULL) {
        free(*state);
        *state = NULL;
    }
    return OK;
}

fmi3Status fmi3SerializedFMUStateSize(void *instance, void *state, size_t *size) {
    (void)instance; (void)state;
    *size = sizeof(State);
    return OK;
}

fmi3Status fmi3SerializeFMUState(void *instance, void *state, uint8_t bytes[], size_t size) {
    (void)instance;
    if (state == NULL || size != sizeof(State)) return ERROR;
    memcpy(bytes, state, sizeof(State));
    return OK;
}

fmi3Status fmi3DeserializeFMUState(void *instance, const uint8_t bytes[], size_t size,
                                   void **state) {
    (void)instance;
    if (size != sizeof(State)) return ERROR;
    State *copy = malloc(sizeof(State));
    if (copy == NULL) return ERROR;
    memcpy(copy, bytes, sizeof(State));
    *state = copy;
    return OK;
}
