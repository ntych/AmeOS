# SPDX-License-Identifier: BSD-2-Clause

KMOD=	ame_coretemp
SRCS=	ame_coretemp_shim.c bus_if.h device_if.h
OBJS+=	ame_coretemp_rs.o
CLEANFILES+=	ame_coretemp_rs.o
RUSTC?=	rustc

.include <bsd.kmod.mk>

ame_coretemp_rs.o: ${.CURDIR}/src/lib.rs
	${RUSTC} --target x86_64-unknown-none --crate-type=lib --emit=obj \
	    --edition=2021 -O -C panic=abort -C code-model=kernel \
	    -C relocation-model=static -C force-unwind-tables=no \
	    -C llvm-args=-disable-memcpy-idiom \
	    -C llvm-args=-max-store-memcpy=256 \
	    -C llvm-args=-max-store-memset=256 \
	    --cfg kmod ${.CURDIR}/src/lib.rs -o ${.TARGET}
