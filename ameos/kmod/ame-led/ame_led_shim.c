/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * A virtual led(4) endpoint. Rust owns the pattern and the output latch.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/module.h>
#include <sys/mutex.h>
#include <sys/callout.h>
#include <sys/sysctl.h>
#include <sys/uio.h>

#define	MAX_INPUT_LEN	512
#define	MAX_PATTERN_LEN	512

/* Keep in sync with the two repr(C) types in src/lib.rs. */
struct ame_led_state {
	int64_t	last_second;
	struct {
		uint8_t	bytes[MAX_PATTERN_LEN];
		uint16_t len;
	} pattern;
	uint16_t cursor;
	uint8_t	count;
	uint8_t	level;
};
CTASSERT(sizeof(struct ame_led_state) == 528);

void	ame_led_init(struct ame_led_state *);
int	ame_led_apply_cmd(struct ame_led_state *, const uint8_t *, size_t,
	    uint8_t *, uint8_t *);
uint8_t	ame_led_tick(struct ame_led_state *, int64_t, uint8_t *, uint8_t *);
uint8_t	ame_led_is_blinking(const struct ame_led_state *);
uint8_t	ame_led_current_level(const struct ame_led_state *);
__dead2 void ame_kmod_panic(void);

void
ame_kmod_panic(void)
{
	panic("ame_led: Rust panic");
}

static struct ame_led_state led;
static struct mtx led_mtx;
static bool led_mtx_inited;
static struct callout led_timer;
static struct cdev *led_dev;
static struct sysctl_ctx_list led_ctx;
static bool led_ctx_inited;

static void
ame_led_timeout(void *arg __unused)
{
	uint8_t set, on;

	mtx_assert(&led_mtx, MA_OWNED);
	if (ame_led_tick(&led, time_second, &set, &on))
		callout_reset(&led_timer, hz / 10, ame_led_timeout, NULL);
}

static int
ame_led_write(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	uint8_t input[MAX_INPUT_LEN], set, on;
	int error, len;
	bool blinking;

	if (uio->uio_resid <= 0 || uio->uio_resid > MAX_INPUT_LEN)
		return (EINVAL);
	len = uio->uio_resid;
	error = uiomove(input, len, uio);
	if (error != 0)
		return (error);

	mtx_lock(&led_mtx);
	blinking = ame_led_is_blinking(&led);
	error = ame_led_apply_cmd(&led, input, len, &set, &on);
	if (error == 0) {
		/* Replacing a running pattern keeps its scheduled tick. */
		if (set)
			callout_stop(&led_timer);
		else if (!blinking)
			callout_reset(&led_timer, hz / 10, ame_led_timeout, NULL);
	}
	mtx_unlock(&led_mtx);
	return (error);
}

static struct cdevsw ame_led_cdevsw = {
	.d_version = D_VERSION,
	.d_write = ame_led_write,
	.d_name = "ame_led",
};

static int
ame_led_status(SYSCTL_HANDLER_ARGS)
{
	int value;

	mtx_lock(&led_mtx);
	value = ame_led_current_level(&led);
	mtx_unlock(&led_mtx);
	return (sysctl_handle_int(oidp, &value, 0, req));
}

static int
ame_led_cleanup(void)
{
	int error;

	if (led_ctx_inited) {
		error = sysctl_ctx_free(&led_ctx);
		if (error != 0)
			return (error);
		led_ctx_inited = false;
	}
	if (led_dev != NULL) {
		destroy_dev(led_dev);
		led_dev = NULL;
	}
	if (led_mtx_inited) {
		/* No more writers. Prevent a running callout from rearming. */
		mtx_lock(&led_mtx);
		ame_led_init(&led);
		callout_stop(&led_timer);
		mtx_unlock(&led_mtx);
		callout_drain(&led_timer);
		mtx_destroy(&led_mtx);
		led_mtx_inited = false;
	}
	return (0);
}

static int
ame_led_load(void)
{
	struct make_dev_args args;
	struct sysctl_oid *node;
	int error;

	mtx_init(&led_mtx, "ame_led", NULL, MTX_DEF);
	led_mtx_inited = true;
	callout_init_mtx(&led_timer, &led_mtx, 0);
	ame_led_init(&led);
	sysctl_ctx_init(&led_ctx);
	led_ctx_inited = true;
	node = SYSCTL_ADD_NODE(&led_ctx, SYSCTL_STATIC_CHILDREN(_dev), OID_AUTO,
	    "ame_led", CTLFLAG_RD | CTLFLAG_MPSAFE, NULL, "Virtual LED");
	error = ENOMEM;
	if (node == NULL || SYSCTL_ADD_PROC(&led_ctx, SYSCTL_CHILDREN(node),
	    OID_AUTO, "status", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    NULL, 0, ame_led_status, "I", "Current LED level") == NULL)
		goto fail;

	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_WAITOK | MAKEDEV_CHECKNAME;
	args.mda_devsw = &ame_led_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	error = make_dev_s(&args, &led_dev, "ame/led/status");
	if (error == 0)
		return (0);
fail:
	(void)ame_led_cleanup();
	return (error);
}

static int
ame_led_modevent(module_t mod __unused, int event, void *arg __unused)
{
	switch (event) {
	case MOD_LOAD:
		return (ame_led_load());
	case MOD_UNLOAD:
		return (ame_led_cleanup());
	default:
		return (EOPNOTSUPP);
	}
}

static moduledata_t ame_led_mod = {
	"ame_led", ame_led_modevent, NULL
};
DECLARE_MODULE(ame_led, ame_led_mod, SI_SUB_DRIVERS, SI_ORDER_MIDDLE);
MODULE_VERSION(ame_led, 1);
