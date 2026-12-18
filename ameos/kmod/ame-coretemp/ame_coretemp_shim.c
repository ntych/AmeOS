/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * FreeBSD cpu(4) attachment and MSR I/O for the Rust DTS decoder.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/bus.h>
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
ame_coretemp_read_msr_cpu(device_t dev, u_int msr_addr, uint64_t *value)
{
	/* Target the attached CPU explicitly and use MSR_OP_SAFE to avoid GPF. */
	return (x86_msr_op(msr_addr, MSR_OP_RENDEZVOUS_ONE |
	    MSR_OP_CPUID(device_get_unit(dev)) | MSR_OP_SAFE | MSR_OP_READ,
	    0, value));
}

static int
ame_coretemp_sysctl(SYSCTL_HANDLER_ARGS)
{
	struct ame_coretemp_softc *sc = arg1;
	struct ame_coretemp_reading reading;
	uint64_t msr;
	int error, val;

	/*
	 * Operate strictly read-only on MSR_THERM_STATUS so loading
	 * `ame_coretemp` alongside stock `coretemp(4)` never clears or steals
	 * hardware throttle / critical event latches owned by stock coretemp.
	 */
	sx_slock(&sc->lock);
	error = ame_coretemp_read_msr_cpu(sc->dev, MSR_THERM_STATUS, &msr);
	if (error == 0)
		error = ame_coretemp_decode_msr(msr, sc->tjmax, &reading);
	sx_sunlock(&sc->lock);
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
		val = reading.clear_msr ? 1 : 0;
		break;
	default:
		return (EINVAL);
	}

	return (sysctl_handle_int(oidp, &val, 0, req));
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
	/* Probe only the applicable register on the target CPU being attached. */
	if (model == 0xe || (model == 0xf && step >= 2))
		have_ext = ame_coretemp_read_msr_cpu(dev, MSR_IA32_EXT_CONFIG,
		    &ext) == 0;
	else if (model != 0x17 && model != 0x1c)
		have_target = ame_coretemp_read_msr_cpu(dev,
		    MSR_IA32_TEMPERATURE_TARGET, &target) == 0;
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
	    "throttle_log", CTLTYPE_INT | CTLFLAG_MPSAFE | CTLFLAG_RD,
	    sc, THROTTLE_LOG, ame_coretemp_sysctl, "I",
	    "Hardware thermal trip log bit (read-only observer)") == NULL)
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
