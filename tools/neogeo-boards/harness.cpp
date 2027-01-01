// Puts random chips right with MAME's own code, for a board, and prints a sum
// of each part. systems/neogeo/examples/board_compare.rs does the same with
// Tessera's. The order of things, and the keys, are from MAME's
// bus/neogeo/{cmc,sma,pcm2,pvc,kof2k2,kof98}.cpp.
//
//     harness <board> <program> <text> <sound> <samples> <sprites>
//
// with the sizes in hexadecimal.

#include "emu.h"
#include "prot_cmc.h"
#include "prot_kof2k2.h"
#include "prot_kof98.h"
#include "prot_pcm2.h"
#include "prot_pvc.h"
#include "prot_sma.h"
#include <cstdlib>

int main(int argc, char **argv)
{
	if (argc != 7)
		return 1;
	std::string board = argv[1];
	std::vector<uint8_t> part[5];
	uint64_t x = 0x9E3779B97F4A7C15;
	for (int i = 0; i < 5; i++) {
		part[i].resize(strtoul(argv[2 + i], nullptr, 16));
		for (auto &byte : part[i]) {
			x ^= x << 13;
			x ^= x >> 7;
			x ^= x << 17;
			byte = x >> 32;
		}
	}
	auto &[p, s, m, v, c] = part;
	machine_config config;
	cmc_prot_device cmc(config, "", nullptr);
	sma_prot_device sma(config, "", nullptr, 0);
	pcm2_prot_device pcm2(config, "", nullptr, 0);
	pvc_prot_device pvc(config, "", nullptr, 0);
	kof98_prot_device kof98(config, "", nullptr, 0);
	kof2002_prot_device blocks(config, "", nullptr, 0);

	auto text = [&] { cmc.sfix_decrypt(c.data(), c.size(), s.data(), s.size()); };
	auto cmc42 = [&](int key) { cmc.cmc42_gfx_decrypt(c.data(), c.size(), key); text(); };
	auto cmc50 = [&](int key, bool own_text = false) {
		std::vector<uint8_t> sound(0x90000);
		cmc.cmc50_m1_decrypt(m.data(), m.size(), sound.data(), sound.size());
		cmc.cmc50_gfx_decrypt(c.data(), c.size(), key);
		if (!own_text)
			text();
	};
	auto halves = [&](int size) { pcm2.decrypt(v.data(), v.size(), size); };
	auto mixed = [&](int which) { pcm2.swap(v.data(), v.size(), which); };

	if (board == "cmc42_zupapa") cmc42(ZUPAPA_GFX_KEY);
	else if (board == "cmc42_mslug3h") cmc42(MSLUG3_GFX_KEY);
	else if (board == "cmc42_ganryu") cmc42(GANRYU_GFX_KEY);
	else if (board == "cmc42_s1945p") cmc42(S1945P_GFX_KEY);
	else if (board == "cmc42_preisle2") cmc42(PREISLE2_GFX_KEY);
	else if (board == "cmc42_bangbead") cmc42(BANGBEAD_GFX_KEY);
	else if (board == "cmc42_nitd") cmc42(NITD_GFX_KEY);
	else if (board == "cmc42_sengoku3") cmc42(SENGOKU3_GFX_KEY);
	else if (board == "cmc42_kof99k") cmc42(KOF99_GFX_KEY);
	else if (board == "sma_kof99") { sma.kof99_decrypt_68k(p.data()); cmc42(KOF99_GFX_KEY); }
	else if (board == "sma_garou") { sma.garou_decrypt_68k(p.data()); cmc42(GAROU_GFX_KEY); }
	else if (board == "sma_garouh") { sma.garouh_decrypt_68k(p.data()); cmc42(GAROU_GFX_KEY); }
	else if (board == "sma_mslug3") { sma.mslug3_decrypt_68k(p.data()); cmc42(MSLUG3_GFX_KEY); }
	else if (board == "sma_mslug3a") { sma.mslug3a_decrypt_68k(p.data()); cmc42(MSLUG3_GFX_KEY); }
	else if (board == "sma_kof2k") { sma.kof2000_decrypt_68k(p.data()); cmc50(KOF2000_GFX_KEY); }
	else if (board == "cmc50_kof2000n") cmc50(KOF2000_GFX_KEY);
	else if (board == "cmc50_kof2001") cmc50(KOF2001_GFX_KEY);
	else if (board == "cmc50_jockeygp") cmc50(JOCKEYGP_GFX_KEY);
	else if (board == "pcm2_mslug4") { cmc50(MSLUG4_GFX_KEY); halves(8); }
	else if (board == "pcm2_ms4p") { cmc50(MSLUG4_GFX_KEY, true); halves(8); }
	else if (board == "pcm2_rotd") { cmc50(ROTD_GFX_KEY); halves(16); }
	else if (board == "pcm2_pnyaa") { cmc50(PNYAA_GFX_KEY); halves(4); }
	else if (board == "k2k2_kof2k2") { blocks.kof2002_decrypt_68k(p.data(), p.size()); cmc50(KOF2002_GFX_KEY); mixed(0); }
	else if (board == "k2k2_kf2k2p") { blocks.kof2002_decrypt_68k(p.data(), p.size()); cmc50(KOF2002_GFX_KEY, true); mixed(0); }
	else if (board == "k2k2_matrim") { blocks.matrim_decrypt_68k(p.data(), p.size()); cmc50(MATRIM_GFX_KEY); mixed(1); }
	else if (board == "k2k2_samsh5") { blocks.samsho5_decrypt_68k(p.data(), p.size()); cmc50(SAMSHO5_GFX_KEY); mixed(4); }
	else if (board == "k2k2_sams5s") { blocks.samsh5sp_decrypt_68k(p.data(), p.size()); cmc50(SAMSHO5SP_GFX_KEY); mixed(6); }
	else if (board == "pvc_mslug5") { pvc.mslug5_decrypt_68k(p.data(), p.size()); cmc50(MSLUG5_GFX_KEY); mixed(2); }
	else if (board == "pvc_svc") { pvc.svc_px_decrypt(p.data(), p.size()); cmc50(SVC_GFX_KEY); mixed(3); }
	else if (board == "pvc_kf2k3") { pvc.kof2003_decrypt_68k(p.data(), p.size()); cmc50(KOF2003_GFX_KEY); mixed(5); }
	else if (board == "pvc_kf2k3h") { pvc.kof2003h_decrypt_68k(p.data(), p.size()); cmc50(KOF2003_GFX_KEY); mixed(5); }
	else if (board == "rom_kof98") {
		kof98.decrypt_68k(p.data(), p.size());
		// The last of it is left as it was, and no one looks there.
		p.resize(0x500000);
	}
	else return 1;

	for (auto &of : part) {
		uint64_t sum = 0xCBF29CE484222325;
		for (uint8_t byte : of)
			sum = (sum ^ byte) * 0x100000001B3;
		printf("%016llx\n", (unsigned long long)sum);
	}
}
