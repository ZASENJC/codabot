#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>

typedef struct CodaCall CodaCall;
typedef void (*CodaReceive)(void *context, const uint8_t *bytes, size_t count);

bool codaIosStart(const uint8_t *bytes, size_t count, void *context, CodaReceive receive);
void codaIosLifecycle(int64_t revision, bool active);
CodaCall *codaIosOpen(const uint8_t *metadata, size_t size, const uint8_t *body, size_t count);
int32_t codaIosRead(const CodaCall *call, void *context, CodaReceive receive);
void codaIosCancel(const CodaCall *call);
void codaIosClose(CodaCall *call);
