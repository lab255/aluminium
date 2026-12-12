/* A C host of the aluminium ABI, built and run by tests/c_client.rs.
 *
 * It follows the contract in aluminium.h: take a handle before
 * alu_app_run(), answer from the event callback through that handle, never
 * touch the app pointer after the run starts. A second, unstarted app shows
 * that the callback deferral belongs to the delivering app alone. A run
 * attempted from another thread fails without consuming the app, which
 * then runs from its own thread.
 * Prints one line per check; exits 0 when every check passed. */
#include "aluminium.h"
#include <stdio.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#else
#include <pthread.h>
#endif

static int failures = 0;

static void check(const char *what, enum AluStatus got, enum AluStatus want) {
  char message[512] = "";
  if (got != ALU_STATUS_OK) alu_last_error(message, sizeof message);
  printf("%s: %s %d (want %d)%s%s\n", got == want ? "ok" : "FAIL", what, (int)got, (int)want,
         message[0] ? ": " : "", message);
  if (got != want) failures++;
}

static enum AluStatus apply_text(AluApp *app, const char *json) {
  return alu_app_apply(app, (const uint8_t *)json, strlen(json));
}

static enum AluStatus handle_text(const AluHandle *handle, const char *json) {
  return alu_handle_apply(handle, (const uint8_t *)json, strlen(json));
}

struct host {
  AluHandle *handle;      /* of the running app */
  AluApp *other;          /* a second app, never run */
  AluHandle *other_handle;
  int batches;
};

static const char *MISSING = "[{\"RemoveNode\":{\"id\":99}}]";

static void on_events(void *user_data, const uint8_t *bytes, size_t len) {
  struct host *host = user_data;
  host->batches++;
  printf("events: %.*s\n", (int)len, (const char *)bytes);
  if (host->batches > 1) return;
  check("callback: own handle, valid batch (deferred)",
        handle_text(host->handle, "[{\"SetProp\":{\"id\":2,\"prop\":{\"Text\":\"answered\"}}}]"),
        ALU_STATUS_OK);
  check("callback: own handle, malformed batch", handle_text(host->handle, "{"),
        ALU_STATUS_DECODE);
  check("callback: own handle, bad op (deferred)", handle_text(host->handle, MISSING),
        ALU_STATUS_OK);
  check("callback: other app, bad op (not deferred)", apply_text(host->other, MISSING),
        ALU_STATUS_OP);
  check("callback: other handle, bad op (not deferred)",
        handle_text(host->other_handle, MISSING), ALU_STATUS_OP);
  char caps[4096];
  size_t caps_len = 0;
  check("callback: live capabilities",
        alu_handle_capabilities(host->handle, caps, sizeof caps, &caps_len), ALU_STATUS_OK);
  if (caps_len == 0 || caps[0] != '{') {
    printf("FAIL: capabilities are not JSON\n");
    failures++;
  }
}

/* alu_app_run() from a thread that does not own the app. */
struct elsewhere {
  AluApp *app;
  enum AluStatus status;
};

#ifdef _WIN32
static DWORD WINAPI run_elsewhere(LPVOID arg) {
  struct elsewhere *e = arg;
  e->status = alu_app_run(e->app, ALU_BACKEND_HEADLESS);
  return 0;
}
static enum AluStatus run_on_another_thread(AluApp *app) {
  struct elsewhere e = {app, ALU_STATUS_OK};
  HANDLE thread = CreateThread(NULL, 0, run_elsewhere, &e, 0, NULL);
  if (!thread) return ALU_STATUS_OK; /* fails the check: no thread ran */
  WaitForSingleObject(thread, INFINITE);
  CloseHandle(thread);
  return e.status;
}
#else
static void *run_elsewhere(void *arg) {
  struct elsewhere *e = arg;
  e->status = alu_app_run(e->app, ALU_BACKEND_HEADLESS);
  return NULL;
}
static enum AluStatus run_on_another_thread(AluApp *app) {
  struct elsewhere e = {app, ALU_STATUS_OK};
  pthread_t thread;
  if (pthread_create(&thread, NULL, run_elsewhere, &e) != 0) return ALU_STATUS_OK; /* fails the check: no thread ran */
  pthread_join(thread, NULL);
  return e.status;
}
#endif

int main(void) {
  const uint8_t *schema;
  size_t schema_len;
  check("schema", alu_schema(&schema, &schema_len), ALU_STATUS_OK);

  AluApp *app = NULL, *other = NULL;
  check("new app", alu_app_new(ALU_FORMAT_JSON, &app), ALU_STATUS_OK);
  check("new other app", alu_app_new(ALU_FORMAT_JSON, &other), ALU_STATUS_OK);
  struct host host = {0};
  host.other = other;
  check("handle", alu_app_handle(app, &host.handle), ALU_STATUS_OK);
  check("other handle", alu_app_handle(other, &host.other_handle), ALU_STATUS_OK);
  check("callback", alu_app_set_event_callback(app, on_events, &host), ALU_STATUS_OK);

  check("bad op before the run", apply_text(app, MISSING), ALU_STATUS_OP);
  check("first batch",
        apply_text(app,
                   "[{\"CreateNode\":{\"id\":1,\"kind\":\"Column\"}},"
                   "{\"CreateNode\":{\"id\":2,\"kind\":\"Label\"}},"
                   "{\"SetProp\":{\"id\":2,\"prop\":{\"Text\":\"hello from C\"}}},"
                   "{\"InsertChild\":{\"parent\":1,\"child\":2,\"before\":null}},"
                   "{\"OpenWindow\":{\"window\":1,\"root\":1,\"options\":{\"title\":\"C\","
                   "\"width\":300,\"height\":200,\"min_width\":100,\"min_height\":100,"
                   "\"titlebar_transparent\":false,\"movable_by_background\":false,"
                   "\"appearance\":\"System\",\"background\":\"Default\"}}}]"),
        ALU_STATUS_OK);

  /* From another thread the run fails and leaves `app` with us. */
  check("run from another thread", run_on_another_thread(app), ALU_STATUS_WRONG_THREAD);
  check("app still ours after the wrong-thread run", apply_text(app, "[]"), ALU_STATUS_OK);

  /* The run consumes `app`; it is not used again. */
  check("headless run", alu_app_run(app, ALU_BACKEND_HEADLESS), ALU_STATUS_OK);
  app = NULL;
  if (host.batches == 0) {
    printf("FAIL: the run delivered no event batch\n");
    failures++;
  }

  check("handle after the run", handle_text(host.handle, "[]"), ALU_STATUS_CLOSED);
  if (alu_handle_is_open(host.handle)) {
    printf("FAIL: the handle is still open after the run\n");
    failures++;
  }
  check("other app still usable", apply_text(other, "[]"), ALU_STATUS_OK);

  check("free other", alu_app_free(other), ALU_STATUS_OK);
  check("free handle", alu_handle_free(host.handle), ALU_STATUS_OK);
  check("free other handle", alu_handle_free(host.other_handle), ALU_STATUS_OK);
  printf("%d failure(s)\n", failures);
  return failures == 0 ? 0 : 1;
}
