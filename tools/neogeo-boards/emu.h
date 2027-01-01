// As much of MAME's own "emu.h" as its files on the Neo Geo's boards need to
// be built alone.
#pragma once
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

#define ATTR_COLD
#define DECLARE_DEVICE_TYPE(name, type) class type;
#define DEFINE_DEVICE_TYPE(name, type, tag, title)
#define NAME(x) x
// The data is as a little-endian computer has it.
#define BYTE_XOR_LE(x) (x)
#define COMBINE_DATA(to) (*(to) = (*(to) & ~mem_mask) | (data & mem_mask))
#define NG_CMC_PROT 0
#define NG_SMA_PROT 0
#define NG_PCM2_PROT 0
#define NG_PVC_PROT 0
#define NG_KOF98_PROT 0
#define NG_KOF2002_PROT 0

typedef uint32_t offs_t;
struct machine_config {};
struct machine_info {
	const char *describe_context() { return ""; }
	struct { const char *name = ""; } sys;
	decltype(sys) &system() { return sys; }
};
struct device_t {
	device_t(const machine_config &, int, const char *, device_t *, uint32_t) {}
	virtual void device_start() {}
	virtual void device_reset() {}
	template <typename T> void save_item(T &) {}
	template <typename... T> void logerror(T...) {}
	machine_info &machine() { static machine_info m; return m; }
};

template <unsigned B, typename T, typename... U> T bitswap(T value, U... bits)
{
	static_assert(sizeof...(bits) == B, "as many bits as are named");
	T to = 0;
	for (unsigned bit : {unsigned(bits)...})
		to = (to << 1) | ((value >> bit) & 1);
	return to;
}

namespace util {
struct sum16_creator {
	static uint16_t simple(const uint8_t *data, uint32_t size)
	{
		uint16_t sum = 0;
		while (size--)
			sum += *data++;
		return sum;
	}
};
}
