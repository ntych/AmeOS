/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * FreeBSD cpu(4) attachment and MSR I/O for the Rust DTS decoder.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/bus.h>
#include <sys/devctl.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/module.h>
#include <sys/sx.h>
#include <sys/sysctl.h>

#include <machine/specialreg.h>
#include <machine/cpufunc.h>
#include <machine/cputypes.h>
#include <machine/md_var.h>

struct ame_coretemp_reading {
	uint8_t	valid;
	int32_t	temp_dk;
	int32_t	delta;
	int32_t	resolution;
	int32_t	tjmax_dk;
	uint8_t	clear_msr;
	uint8_t	critical_event;
};
CTASSERT(sizeof(struct ame_coretemp_reading) == 24);

#define	WARN_SUSPECT_TARGET	1
#define	WARN_MISSING_MSR	2

uint8_t	ame_coretemp_model_supported(uint32_t);
int	ame_coretemp_resolve_tjmax(uint32_t, uint32_t, uint8_t, uint64_t,
	    uint8_t, uint64_t, int32_t *, uint8_t *);
int	ame_coretemp_decode_msr(uint64_t, int32_t, struct ame_coretemp_reading *);
int	ame_coretemp_validate_throttle_write(int32_t);
__dead2 void ame_kmod_panic(void);

void
ame_kmod_panic(void)
{
	panic("ame_coretemp: Rust panic");
}

struct ame_coretemp_softc {
	device_t dev;
	struct sysctl_ctx_list ctx;
	struct sx lock;
	int32_t	tjmax;
	int	throttle_log;
};

enum sensor {
	TEMPERATURE, DELTA, RESOLUTION, TJMAX, THROTTLE_LOG
};

static void
ame_coretemp_identify(driver_t *driver __unused, device_t parent)
{
	u_int regs[4];

	if (device_find_child(parent, "ame_coretemp", DEVICE_UNIT_ANY) != NULL ||
	    cpu_vendor_id != CPU_VENDOR_INTEL || cpu_high < 6)
		return;
	do_cpuid(0x06, regs);
	if ((regs[0] & 1) == 0)
		return;
	if (device_add_child(parent, "ame_coretemp", device_get_unit(parent)) ==
	    NULL)
		device_printf(parent, "cannot add ame_coretemp child\n");
}

static int
ame_coretemp_probe(device_t dev)
{
	if (resource_disabled("ame_coretemp", 0) ||
	    !ame_coretemp_model_supported(CPUID_TO_MODEL(cpu_id)))
		return (ENXIO);
	device_set_desc(dev, "Intel on-die thermal sensor");
	if (!bootverbose && device_get_unit(dev) != 0)
		device_quiet(dev);
	return (BUS_PROBE_GENERIC);
}

static int
ame_coretemp_status(struct ame_coretemp_softc *sc, u_int op, uint64_t *value)
{
	/* A guest may advertise DTS but fault on reads or writes. */
	return (x86_msr_op(MSR_THERM_STATUS, MSR_OP_RENDEZVOUS_ONE |
	    MSR_OP_CPUID(device_get_unit(sc->dev)) | MSR_OP_SAFE | op, 0,
	    value));
}

static void
ame_coretemp_notify(struct ame_coretemp_softc *sc, uint64_t msr)
{
	struct ame_coretemp_reading reading;
	char temp[16];

	/*
	 * Like coretemp_get_val_sysctl, use the raw delta for devctl even
	 * when the valid bit is clear. The sysctl still reports -1.
	 */
	if (ame_coretemp_decode_msr(msr | (1ULL << 31), sc->tjmax,
	    &reading) != 0)
		return;
	device_printf(sc->dev,
	    "critical temperature detected, suggest system shutdown\n");
	snprintf(temp, sizeof(temp), "%d", reading.temp_dk);
	devctl_notify("ame_coretemp", "Thermal", temp, "notify=0xcc");
}

static int
ame_coretemp_sysctl(SYSCTL_HANDLER_ARGS)
{
	struct ame_coretemp_softc *sc = arg1;
	struct ame_coretemp_reading reading;
	uint64_t msr;
	int error, val;

	/* Serialize hardware acknowledgement and the software latch. */
	sx_xlock(&sc->lock);
	error = ame_coretemp_status(sc, MSR_OP_READ, &msr);
	if (error == 0)
		error = ame_coretemp_decode_msr(msr, sc->tjmax, &reading);
	if (error != 0) {
		sx_xunlock(&sc->lock);
		return (error);
	}
	if (reading.clear_msr) {
		sc->throttle_log = 1;
		error = ame_coretemp_status(sc, MSR_OP_WRITE, NULL);
	}
	val = sc->throttle_log;
	sx_xunlock(&sc->lock);

	/* Stock coretemp's throttle_log handler only acknowledges events. */
	if (arg2 != THROTTLE_LOG && reading.critical_event)
		ame_coretemp_notify(sc, msr);
	if (error != 0)
		return (error);
	switch (arg2) {
	case TEMPERATURE:
		val = reading.temp_dk;
		break;
	case DELTA:
		val = reading.delta;
		break;
	case RESOLUTION:
		val = reading.resolution;
		break;
	case TJMAX:
		val = reading.tjmax_dk;
		break;
	case THROTTLE_LOG:
		break;
	default:
		return (EINVAL);
	}

	error = sysctl_handle_int(oidp, &val, 0, req);
	if (error != 0 || req->newptr == NULL || arg2 != THROTTLE_LOG)
		return (error);
	error = ame_coretemp_validate_throttle_write(val);
	if (error != 0)
		return (error);
	sx_xlock(&sc->lock);
	error = ame_coretemp_status(sc, MSR_OP_WRITE, NULL);
	if (error == 0)
		sc->throttle_log = 0;
	sx_xunlock(&sc->lock);
	return (error);
}

static int
ame_coretemp_detach(device_t dev)
{
	struct ame_coretemp_softc *sc = device_get_softc(dev);
	int error;

	/* Drain handlers before newbus releases the softc and its lock. */
	error = sysctl_ctx_free(&sc->ctx);
	if (error == 0)
		sx_destroy(&sc->lock);
	return (error);
}

static int
ame_coretemp_attach(device_t dev)
{
	static const struct {
		enum sensor id;
		const char *name;
		const char *format;
		const char *description;
	} sensors[] = {
		{ TEMPERATURE, "temperature", "IK", "Current temperature" },
		{ DELTA, "delta", "I", "Degrees below TCC activation" },
		{ RESOLUTION, "resolution", "I", "Thermal sensor resolution" },
		{ TJMAX, "tjmax", "IK", "TCC activation temperature" },
	};
	struct ame_coretemp_softc *sc = device_get_softc(dev);
	struct sysctl_oid *node;
	uint64_t ext = 0, target = 0;
	uint32_t model, step;
	uint8_t have_ext = 0, have_target = 0, warning;
	int error;
	u_int i;

	sc->dev = dev;
	model = CPUID_TO_MODEL(cpu_id);
	step = CPUID_TO_STEPPING(cpu_id);
	/* Probe only the applicable register, including the undocumented one. */
	if (model == 0xe || (model == 0xf && step >= 2))
		have_ext = rdmsr_safe(MSR_IA32_EXT_CONFIG, &ext) == 0;
	else if (model != 0x17 && model != 0x1c)
		have_target = rdmsr_safe(MSR_IA32_TEMPERATURE_TARGET, &target) == 0;
	error = ame_coretemp_resolve_tjmax(model, step, have_ext, ext,
	    have_target, target, &sc->tjmax, &warning);
	if (error != 0)
		return (error);
	if (warning == WARN_SUSPECT_TARGET)
		device_printf(dev, "suspect Tj(target) %u C, using 100 C\n",
		    (u_int)((target >> 16) & 0xff));
	else if (warning == WARN_MISSING_MSR)
		device_printf(dev, "TjMax MSR unavailable, using 100 C\n");
	if (bootverbose)
		device_printf(dev, "Setting TjMax=%d\n", sc->tjmax);

	sx_init(&sc->lock, "ame_coretemp");
	sysctl_ctx_init(&sc->ctx);
	node = SYSCTL_ADD_NODE(&sc->ctx,
	    SYSCTL_CHILDREN(device_get_sysctl_tree(device_get_parent(dev))),
	    OID_AUTO, "ame_coretemp", CTLFLAG_RD | CTLFLAG_MPSAFE, NULL,
	    "Per-CPU thermal information");
	if (node == NULL)
		goto fail;
	for (i = 0; i < nitems(sensors); i++) {
		if (SYSCTL_ADD_PROC(&sc->ctx, SYSCTL_CHILDREN(node), OID_AUTO,
		    sensors[i].name, CTLTYPE_INT | CTLFLAG_MPSAFE | CTLFLAG_RD,
		    sc, sensors[i].id, ame_coretemp_sysctl, sensors[i].format,
		    sensors[i].description) == NULL)
			goto fail;
	}
	if (SYSCTL_ADD_PROC(&sc->ctx, SYSCTL_CHILDREN(node), OID_AUTO,
	    "throttle_log", CTLTYPE_INT | CTLFLAG_MPSAFE | CTLFLAG_RW,
	    sc, THROTTLE_LOG, ame_coretemp_sysctl, "I",
	    "Thermal trip (write 0 to clear)") == NULL)
		goto fail;
	return (0);
fail:
	ame_coretemp_detach(dev);
	return (ENOMEM);
}

static device_method_t ame_coretemp_methods[] = {
	DEVMETHOD(device_identify,	ame_coretemp_identify),
	DEVMETHOD(device_probe,		ame_coretemp_probe),
	DEVMETHOD(device_attach,	ame_coretemp_attach),
	DEVMETHOD(device_detach,	ame_coretemp_detach),
	DEVMETHOD_END
};

static driver_t ame_coretemp_driver = {
	"ame_coretemp", ame_coretemp_methods, sizeof(struct ame_coretemp_softc)
};

DRIVER_MODULE(ame_coretemp, cpu, ame_coretemp_driver, NULL, NULL);
MODULE_VERSION(ame_coretemp, 1);
