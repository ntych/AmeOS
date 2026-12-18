/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Thin FreeBSD KLD shim for the Rust `ame_null` driver (`/dev/ame/null`,
 * `/dev/ame/zero`, `/dev/ame/full`), delegating device policy to Rust.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/uio.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/module.h>
#include <sys/mutex.h>
#include <sys/disk.h>
#include <sys/filio.h>
#include <sys/event.h>

#include <machine/vmparam.h>

#define	AME_DEV_NULL			0
#define	AME_DEV_ZERO			1
#define	AME_DEV_FULL			2

#define	AME_IOCTL_OTHER			0
#define	AME_IOCTL_FIONBIO		1
#define	AME_IOCTL_FIOASYNC		2
#define	AME_IOCTL_DIOCSKERNELDUMP	3

#define	AME_EVFILT_OTHER		0
#define	AME_EVFILT_READ			1
#define	AME_EVFILT_WRITE		2

#define	AME_FOP_ZERO			0
#define	AME_FOP_ONE			1

#define	AME_IOCTL_ACT_NONE		0
#define	AME_IOCTL_ACT_REMOVE_DUMPERS	1

/* Symbols exported by `ame_null_rs.o` (compiled from `src/lib.rs`). */
size_t	ame_null_zero_chunk(ssize_t resid, size_t zero_region_size);
int	ame_null_write(uint8_t dev_tag, uint8_t *out_consume_all);
int	ame_null_ioctl(uint8_t dev_tag, uint8_t cmd_tag, int async_flag,
	    uint8_t *out_action);
int	ame_null_kqfilter(uint8_t dev_tag, uint8_t filter_tag,
	    uint8_t *out_fop);
__dead2 void ame_kmod_panic(void);

void
ame_kmod_panic(void)
{
	panic("ame_null: unexpected panic in Rust kmod core");
}

static struct cdev *ame_full_dev;
static struct cdev *ame_null_dev;
static struct cdev *ame_zero_dev;
static struct mtx ame_kq_mtx;
static bool ame_kq_mtx_inited;
static bool ame_kq_unloading;
static u_int ame_active_knotes;

static d_read_t ame_null_cdev_read;
static d_read_t ame_zero_cdev_read;
static d_write_t ame_cdev_write;
static d_ioctl_t ame_cdev_ioctl;
static d_kqfilter_t ame_cdev_kqfilter;

static void
ame_knote_detach(struct knote *kn __unused)
{
	mtx_lock(&ame_kq_mtx);
	if (ame_active_knotes > 0)
		ame_active_knotes--;
	mtx_unlock(&ame_kq_mtx);
}

static int
ame_knote_copy(struct knote *kn __unused, struct proc *p1 __unused)
{
	mtx_lock(&ame_kq_mtx);
	if (ame_kq_unloading) {
		mtx_unlock(&ame_kq_mtx);
		return (ENXIO);
	}
	ame_active_knotes++;
	mtx_unlock(&ame_kq_mtx);
	return (0);
}

static int
ame_one_ev(struct knote *kn __unused, long hint __unused)
{
	return (1);
}

static int
ame_zero_ev(struct knote *kn __unused, long hint __unused)
{
	return (0);
}

static const struct filterops ame_one_fop = {
	.f_isfd =	1,
	.f_detach =	ame_knote_detach,
	.f_event =	ame_one_ev,
	.f_copy =	ame_knote_copy,
};

static const struct filterops ame_zero_fop = {
	.f_isfd =	1,
	.f_detach =	ame_knote_detach,
	.f_event =	ame_zero_ev,
	.f_copy =	ame_knote_copy,
};

static struct cdevsw ame_full_cdevsw = {
	.d_version =	D_VERSION,
	.d_read =	ame_zero_cdev_read,
	.d_write =	ame_cdev_write,
	.d_ioctl =	ame_cdev_ioctl,
	.d_kqfilter =	ame_cdev_kqfilter,
	.d_name =	"ame_full",
};

static struct cdevsw ame_null_cdevsw = {
	.d_version =	D_VERSION,
	.d_read =	ame_null_cdev_read,
	.d_write =	ame_cdev_write,
	.d_ioctl =	ame_cdev_ioctl,
	.d_kqfilter =	ame_cdev_kqfilter,
	.d_name =	"ame_null",
};

static struct cdevsw ame_zero_cdevsw = {
	.d_version =	D_VERSION,
	.d_read =	ame_zero_cdev_read,
	.d_write =	ame_cdev_write,
	.d_ioctl =	ame_cdev_ioctl,
	.d_kqfilter =	ame_cdev_kqfilter,
	.d_name =	"ame_zero",
	.d_flags =	D_MMAP_ANON,
};

static uint8_t
ame_dev_tag(struct cdev *dev)
{
	if (dev->si_devsw == &ame_null_cdevsw)
		return (AME_DEV_NULL);
	if (dev->si_devsw == &ame_zero_cdevsw)
		return (AME_DEV_ZERO);
	return (AME_DEV_FULL);
}

static int
ame_null_cdev_read(struct cdev *dev __unused, struct uio *uio __unused,
    int flags __unused)
{
	return (0);
}

static int
ame_zero_cdev_read(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{
	void *zbuf;
	size_t len;
	int error = 0;

	KASSERT(uio->uio_rw == UIO_READ,
	    ("Can't be in %s for write", __func__));
	zbuf = __DECONST(void *, zero_region);
	while (error == 0) {
		len = ame_null_zero_chunk(uio->uio_resid, ZERO_REGION_SIZE);
		if (len == 0)
			break;
		error = uiomove(zbuf, len, uio);
	}
	return (error);
}

static int
ame_cdev_write(struct cdev *dev, struct uio *uio, int flags __unused)
{
	uint8_t consume = 0;
	int error;

	error = ame_null_write(ame_dev_tag(dev), &consume);
	if (error == 0 && consume != 0)
		uio->uio_resid = 0;
	return (error);
}

static int
ame_cdev_ioctl(struct cdev *dev, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td __unused)
{
	struct diocskerneldump_arg kda;
	uint8_t cmd_tag, action = AME_IOCTL_ACT_NONE;
	int async_flag = 0;
	int error;

	switch (cmd) {
	case DIOCSKERNELDUMP:
		cmd_tag = AME_IOCTL_DIOCSKERNELDUMP;
		break;
	case FIONBIO:
		cmd_tag = AME_IOCTL_FIONBIO;
		break;
	case FIOASYNC:
		cmd_tag = AME_IOCTL_FIOASYNC;
		async_flag = *(int *)data;
		break;
	default:
		cmd_tag = AME_IOCTL_OTHER;
		break;
	}

	error = ame_null_ioctl(ame_dev_tag(dev), cmd_tag, async_flag, &action);
	if (error == 0 && action == AME_IOCTL_ACT_REMOVE_DUMPERS) {
		bzero(&kda, sizeof(kda));
		kda.kda_index = KDA_REMOVE_ALL;
		error = dumper_remove(NULL, &kda);
	}
	return (error);
}

static int
ame_cdev_kqfilter(struct cdev *dev, struct knote *kn)
{
	uint8_t filter_tag, fop = AME_FOP_ZERO;
	int error;

	switch (kn->kn_filter) {
	case EVFILT_READ:
		filter_tag = AME_EVFILT_READ;
		break;
	case EVFILT_WRITE:
		filter_tag = AME_EVFILT_WRITE;
		break;
	default:
		filter_tag = AME_EVFILT_OTHER;
		break;
	}

	error = ame_null_kqfilter(ame_dev_tag(dev), filter_tag, &fop);
	if (error != 0)
		return (error);
	mtx_lock(&ame_kq_mtx);
	if (ame_kq_unloading) {
		mtx_unlock(&ame_kq_mtx);
		return (ENXIO);
	}
	ame_active_knotes++;
	mtx_unlock(&ame_kq_mtx);
	kn->kn_fop = (fop == AME_FOP_ONE) ? &ame_one_fop : &ame_zero_fop;
	return (0);
}

static int
ame_null_cleanup(void)
{
	if (ame_kq_mtx_inited) {
		mtx_lock(&ame_kq_mtx);
		if (ame_active_knotes > 0) {
			mtx_unlock(&ame_kq_mtx);
			return (EBUSY);
		}
		ame_kq_unloading = true;
		mtx_unlock(&ame_kq_mtx);
	}
	if (ame_zero_dev != NULL) {
		destroy_dev(ame_zero_dev);
		ame_zero_dev = NULL;
	}
	if (ame_null_dev != NULL) {
		destroy_dev(ame_null_dev);
		ame_null_dev = NULL;
	}
	if (ame_full_dev != NULL) {
		destroy_dev(ame_full_dev);
		ame_full_dev = NULL;
	}
	if (ame_kq_mtx_inited) {
		mtx_destroy(&ame_kq_mtx);
		ame_kq_mtx_inited = false;
	}
	return (0);
}

static int
ame_null_modevent(module_t mod __unused, int type, void *data __unused)
{
	struct make_dev_args args;
	int error;

	switch (type) {
	case MOD_LOAD:
		if (bootverbose)
			printf("ame_null: <Rust full, null, zero devices>\n");
		mtx_init(&ame_kq_mtx, "ame_null kq", NULL, MTX_DEF);
		ame_kq_mtx_inited = true;
		ame_kq_unloading = false;
		ame_active_knotes = 0;

		make_dev_args_init(&args);
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_WHEEL;
		args.mda_mode = 0666;

		args.mda_devsw = &ame_full_cdevsw;
		error = make_dev_s(&args, &ame_full_dev, "ame/full");
		if (error != 0) {
			(void)ame_null_cleanup();
			return (error);
		}

		args.mda_devsw = &ame_null_cdevsw;
		error = make_dev_s(&args, &ame_null_dev, "ame/null");
		if (error != 0) {
			(void)ame_null_cleanup();
			return (error);
		}

		args.mda_devsw = &ame_zero_cdevsw;
		error = make_dev_s(&args, &ame_zero_dev, "ame/zero");
		if (error != 0) {
			(void)ame_null_cleanup();
			return (error);
		}
		break;

	case MOD_UNLOAD:
		return (ame_null_cleanup());

	case MOD_SHUTDOWN:
		break;

	default:
		return (EOPNOTSUPP);
	}
	return (0);
}

DEV_MODULE(ame_null, ame_null_modevent, NULL);
MODULE_VERSION(ame_null, 1);
