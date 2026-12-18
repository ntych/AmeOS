/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Thin FreeBSD KLD shim for the Rust `ame_backlight` driver
 * (`/dev/ame/backlight0`), compatible with FreeBSD `backlight(8)` ioctls.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/module.h>
#include <sys/sx.h>
#include <sys/sysctl.h>
#include <sys/backlight.h>

#define	AME_BL_IOCTL_UNKNOWN		0
#define	AME_BL_IOCTL_GET_STATUS		1
#define	AME_BL_IOCTL_UPDATE_STATUS	2
#define	AME_BL_IOCTL_GET_INFO		3

struct ame_backlight_state {
	uint32_t	brightness;
	uint32_t	nlevels;
	uint32_t	levels[BACKLIGHTMAXLEVELS];
	char		name[BACKLIGHTMAXNAMELENGTH];
	uint32_t	kind;
};
CTASSERT(sizeof(struct ame_backlight_state) == 476);

/* Symbols exported by `ame_backlight_rs.o` (compiled from `src/lib.rs`). */
int	ame_backlight_init(struct ame_backlight_state *state,
	    uint32_t initial_brightness, uint32_t kind,
	    const char *name_ptr, size_t name_len);
int	ame_backlight_ioctl(struct ame_backlight_state *state,
	    uint8_t cmd_tag, struct backlight_props *props,
	    struct backlight_info *info, uint8_t *out_changed);
uint32_t ame_backlight_current(const struct ame_backlight_state *state);
__dead2 void ame_kmod_panic(void);

void
ame_kmod_panic(void)
{
	panic("ame_backlight: unexpected panic in Rust kmod core");
}

static struct sx ame_bl_sx;
static struct ame_backlight_state ame_bl_state;
static struct cdev *ame_bl_dev;
static struct sysctl_ctx_list ame_bl_sysctl_ctx;

static d_ioctl_t ame_bl_cdev_ioctl;

static int
ame_bl_cdev_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int fflag __unused, struct thread *td __unused)
{
	struct backlight_props props;
	struct backlight_info info;
	uint8_t changed = 0;
	int error;

	sx_xlock(&ame_bl_sx);
	switch (cmd) {
	case BACKLIGHTGETSTATUS:
		bcopy(data, &props, sizeof(props));
		error = ame_backlight_ioctl(&ame_bl_state,
		    AME_BL_IOCTL_GET_STATUS, &props, NULL, &changed);
		if (error == 0)
			bcopy(&props, data, sizeof(props));
		break;
	case BACKLIGHTUPDATESTATUS:
		bcopy(data, &props, sizeof(props));
		error = ame_backlight_ioctl(&ame_bl_state,
		    AME_BL_IOCTL_UPDATE_STATUS, &props, NULL, &changed);
		if (error == 0)
			bcopy(&props, data, sizeof(props));
		break;
	case BACKLIGHTGETINFO:
		bzero(&info, sizeof(info));
		error = ame_backlight_ioctl(&ame_bl_state,
		    AME_BL_IOCTL_GET_INFO, NULL, &info, &changed);
		if (error == 0)
			bcopy(&info, data, sizeof(info));
		break;
	default:
		error = ame_backlight_ioctl(&ame_bl_state,
		    AME_BL_IOCTL_UNKNOWN, NULL, NULL, &changed);
		break;
	}
	sx_xunlock(&ame_bl_sx);
	return (error);
}

static struct cdevsw ame_bl_cdevsw = {
	.d_version =	D_VERSION,
	.d_ioctl =	ame_bl_cdev_ioctl,
	.d_name =	"ame_backlight",
};

static int
ame_bl_brightness_sysctl(SYSCTL_HANDLER_ARGS)
{
	uint32_t val;

	sx_slock(&ame_bl_sx);
	val = ame_backlight_current(&ame_bl_state);
	sx_sunlock(&ame_bl_sx);
	return (sysctl_handle_int(oidp, &val, 0, req));
}

static int
ame_backlight_modevent(module_t mod __unused, int type, void *data __unused)
{
	struct make_dev_args args;
	struct sysctl_oid *tree;
	static const char devname[] = "ameos-rust-backlight";
	int error;

	switch (type) {
	case MOD_LOAD:
		sx_init(&ame_bl_sx, "ame_backlight sx");
		error = ame_backlight_init(&ame_bl_state, 80,
		    BACKLIGHT_TYPE_PANEL, devname, sizeof(devname) - 1);
		if (error != 0) {
			sx_destroy(&ame_bl_sx);
			return (error);
		}
		make_dev_args_init(&args);
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		args.mda_devsw = &ame_bl_cdevsw;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_VIDEO;
		args.mda_mode = 0660;
		error = make_dev_s(&args, &ame_bl_dev, "ame/backlight0");
		if (error != 0) {
			sx_destroy(&ame_bl_sx);
			return (error);
		}
		sysctl_ctx_init(&ame_bl_sysctl_ctx);
		tree = SYSCTL_ADD_NODE(&ame_bl_sysctl_ctx,
		    SYSCTL_STATIC_CHILDREN(_dev), OID_AUTO, "ame_backlight",
		    CTLFLAG_RD | CTLFLAG_MPSAFE, NULL,
		    "AmeOS Rust backlight driver");
		if (tree != NULL) {
			SYSCTL_ADD_PROC(&ame_bl_sysctl_ctx,
			    SYSCTL_CHILDREN(tree), OID_AUTO, "brightness",
			    CTLTYPE_UINT | CTLFLAG_RD | CTLFLAG_MPSAFE,
			    NULL, 0, ame_bl_brightness_sysctl, "IU",
			    "Current brightness percentage (0..100)");
		}
		break;

	case MOD_UNLOAD:
		sysctl_ctx_free(&ame_bl_sysctl_ctx);
		if (ame_bl_dev != NULL) {
			destroy_dev(ame_bl_dev);
			ame_bl_dev = NULL;
		}
		sx_destroy(&ame_bl_sx);
		break;

	case MOD_SHUTDOWN:
		break;

	default:
		return (EOPNOTSUPP);
	}
	return (0);
}

DEV_MODULE(ame_backlight, ame_backlight_modevent, NULL);
MODULE_VERSION(ame_backlight, 1);
