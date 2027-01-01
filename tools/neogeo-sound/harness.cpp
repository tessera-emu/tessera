// Runs a script of register writes through ymfm's YM2610, for
// tools/compare-neogeo-sound.sh to set beside Tessera's port of it. Built
// with ymfm's files, which the script fetches; they aren't kept here.
// Usage: harness SCRIPT OUT
// Script: 0 n(u32le) = n samples; 1 port data = write; 2 port = read;
// 3 = the interrupt; 4 = reset.
#include <cstdio>
#include <vector>
#include "ymfm_opn.h"

struct Board : ymfm::ymfm_interface {
    long long now = 0, busy = 0;
    int timer[2] = {-1, -1};
    bool irq = false;
    std::vector<uint8_t> roms[2];
    Board() {
        uint32_t v = 1;
        for (int i = 0; i < 2; i++)
            for (int n = 0; n < 0x40000 << i; n++) {
                v = v * 1664525 + 1013904223;
                roms[i].push_back(v >> 24);
            }
    }
    void ymfm_set_timer(uint32_t n, int32_t clocks) override { timer[n] = clocks; }
    void ymfm_set_busy_end(uint32_t clocks) override { busy = now + clocks; }
    bool ymfm_is_busy() override { return now < busy; }
    void ymfm_update_irq(bool on) override { irq = on; }
    uint8_t ymfm_external_read(ymfm::access_class type, uint32_t at) override {
        auto &rom = roms[type == ymfm::ACCESS_ADPCM_B];
        return at < rom.size() ? rom[at] : 0;
    }
    void tick() {
        now += 144;
        for (int i = 0; i < 2; i++)
            if (timer[i] >= 0 && (timer[i] -= 144) <= 0) m_engine->engine_timer_expired(i);
    }
};

int main(int, char **argv) {
    Board board;
    ymfm::ym2610 chip(board);
    chip.set_fidelity(ymfm::OPN_FIDELITY_MIN);
    chip.reset();
    FILE *in = fopen(argv[1], "rb"), *out = fopen(argv[2], "wb");
    if (!in || !out) return 2;
    for (int op; (op = fgetc(in)) != EOF;) {
        if (op == 0) {
            uint32_t n = 0;
            for (int i = 0; i < 4; i++) n |= uint32_t(fgetc(in)) << 8 * i;
            while (n--) {
                ymfm::ym2610::output_data data;
                board.tick();
                chip.generate(&data);
                fwrite(data.data, 4, 3, out);
            }
        } else if (op == 1) {
            int port = fgetc(in);
            chip.write(port, fgetc(in));
        } else if (op == 2) {
            fputc(chip.read(fgetc(in)), out);
        } else if (op == 3) {
            fputc(board.irq, out);
        } else if (op == 4) {
            chip.reset();
        }
    }
    return fclose(out);
}
