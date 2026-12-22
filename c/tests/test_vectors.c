#define TASKBAR_WIDGETS_IMPLEMENTATION
#include "../taskbar_widgets.h"

#include <stddef.h>
#include <stdio.h>
#include <string.h>

struct expect_slot {
    const char *id;
    uint32_t offset, width;
    int32_t left, right;
};

struct vector {
    const char *name, *monitor;
    uint32_t dpi;
    int32_t tray_left;
    tbw_input input;
    const char *leader;
    const char *const *live;
    int live_count;
    int has_slots;
    const struct expect_slot *slots;
    int slot_count;
    const char *const *squeezed;
    int squeezed_count;
};

#include "vectors.h"

static int failures;

static void fail(const char *name, const char *what)
{
    printf("FAIL %s: %s\n", name, what);
    failures++;
}

static const char *id_of(const struct vector *v, int widget)
{
    return widget >= 0 ? v->input.widgets[widget].id : NULL;
}

static int same(const char *a, const char *b)
{
    return (!a && !b) || (a && b && strcmp(a, b) == 0);
}

static void run(const struct vector *v)
{
    tbw_layout l;
    int i;
    tbw_compute(&v->input, v->monitor, &l);
    if (!same(id_of(v, l.leader), v->leader))
        fail(v->name, "leader");
    if (l.live_count != v->live_count)
        fail(v->name, "live count");
    for (i = 0; i < l.live_count && i < v->live_count; i++)
        if (!same(id_of(v, l.live[i]), v->live[i]))
            fail(v->name, "live");
    if (l.squeezed_count != v->squeezed_count)
        fail(v->name, "squeezed count");
    for (i = 0; i < l.squeezed_count && i < v->squeezed_count; i++)
        if (!same(id_of(v, l.squeezed[i]), v->squeezed[i]))
            fail(v->name, "squeezed");
    if (l.has_space != v->has_slots)
        fail(v->name, "space");
    if (l.slot_count != v->slot_count)
        fail(v->name, "slot count");
    for (i = 0; i < l.slot_count && i < v->slot_count; i++) {
        const struct expect_slot *x = &v->slots[i];
        int32_t left, right;
        tbw_to_physical(v->tray_left, v->dpi, &l.slots[i], &left, &right);
        if (!same(id_of(v, l.slots[i].widget), x->id) || l.slots[i].offset != x->offset ||
            l.slots[i].width != x->width || left != x->left || right != x->right)
            fail(v->name, "slot");
    }
}

static void key(const char *path, const char *expect)
{
    uint16_t wide[400];
    char out[TBW_MAX_MONITOR + 1];
    size_t i;
    for (i = 0; path[i]; i++)
        wide[i] = (unsigned char)path[i];
    wide[i] = 0;
    tbw_monitor_key(wide, out);
    if (strcmp(out, expect) != 0)
        fail("monitor key", path);
}

static void names(void)
{
    static const char *const good[] = {"tsprnay.barograph", "a.b", "my-name.tool-2"};
    static const char *const bad[] = {"", "barograph", "Tsprnay.barograph", "a.b.c", ".b", "a.", "a b.c", "a_b.c"};
    static const uint16_t odd[] = {'A', '\\', 'B', 0xE9, 0xD83D, 0xDE00, 0};
    char id[80], out[TBW_MAX_MONITOR + 1], longest[301];
    size_t i;
    for (i = 0; i < sizeof good / sizeof *good; i++)
        if (!tbw_valid_id(good[i]))
            fail("valid id", good[i]);
    for (i = 0; i < sizeof bad / sizeof *bad; i++)
        if (tbw_valid_id(bad[i]))
            fail("invalid id", bad[i]);
    memset(id, 'b', sizeof id);
    id[0] = 'a';
    id[1] = '.';
    id[64] = 0;
    if (!tbw_valid_id(id))
        fail("valid id", "64 bytes");
    id[64] = 'b';
    id[65] = 0;
    if (tbw_valid_id(id))
        fail("invalid id", "65 bytes");

    key("\\\\?\\DISPLAY#DEL41A8#5&1c0f2d4b&0&UID4357#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}",
        "display#del41a8#5&1c0f2d4b&0&uid4357#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}");
    key("\\\\.\\DISPLAY1", "display1");
    tbw_monitor_key(odd, out);
    if (strcmp(out, "a#b___") != 0)
        fail("monitor key", "non-ASCII");
    memset(longest, 'x', 300);
    longest[300] = 0;
    memset(out, 0, sizeof out);
    key(longest, longest + 45);
}

#ifdef _WIN32
static void when_to_measure(void)
{
    if (!tbw__due(0, 0, 0, 0) || !tbw__due(1, 0, 1, 0) || !tbw__due(1, 30000, 0, 0) || !tbw__due(1, 1000, 0, 1))
        fail("measure", "due");
    if (tbw__due(1, 29000, 0, 0) || tbw__due(1, 500, 0, 1))
        fail("measure", "not due");
}
#endif

int main(void)
{
    size_t i, n = sizeof vectors / sizeof *vectors;
    for (i = 0; i < n; i++)
        run(&vectors[i]);
    names();
#ifdef _WIN32
    when_to_measure();
#endif
    printf("%d vectors, %d failures\n", (int)n, failures);
    return failures != 0;
}
