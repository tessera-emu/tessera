/* Runs a script of register writes through the original Nuked-OPN2, for
   tools/compare-megadrive-fm.sh to set beside Tessera's port of it. Built
   with ym3438.c and ym3438.h, which the script fetches; they aren't kept here.
   Usage: harness MODEL SCRIPT OUT | harness MODEL bench N (MODEL 0: YM2612, 1: YM3438)
   Script: 0 n(u32le) = clock n steps; 1 port data = write; 2 port = read; 3 v = test pin; 4 = reset; 5 = read irq pin; 6 = read test pin. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "ym3438.h"

static ym3438_t chip;

static void wr(int reg, int part, int v) {
    Bit16s b[2]; int i;
    OPN2_Write(&chip, part * 2, reg);
    for (i = 0; i < 2; i++) OPN2_Clock(&chip, b);
    OPN2_Write(&chip, part * 2 + 1, v);
    for (i = 0; i < 30; i++) OPN2_Clock(&chip, b);
}

int main(int argc, char **argv) {
    int model = atoi(argv[1]);
    OPN2_SetChipType(model ? ym3438_mode_readmode : ym3438_mode_ym2612);
    OPN2_Reset(&chip);
    if (!strcmp(argv[2], "bench")) {
        long long n = atoll(argv[3]), i; long long sum = 0; Bit16s b[2]; int part, c, op;
        static const int ops[4] = {0, 8, 4, 12};
        for (part = 0; part < 2; part++) for (c = 0; c < 3; c++) {
            for (op = 0; op < 4; op++) {
                int o = ops[op] + c;
                wr(0x30 + o, part, 0x01 + op); wr(0x40 + o, part, op == 3 ? 0 : 0x18); wr(0x50 + o, part, 0x1f);
                wr(0x60 + o, part, 0x05); wr(0x70 + o, part, 0x02); wr(0x80 + o, part, 0x25); wr(0x90 + o, part, 0);
            }
            wr(0xa4 + c, part, 0x22 + part * 8 + c); wr(0xa0 + c, part, 0x69 + c * 40);
            wr(0xb0 + c, part, 0x20 + ((part * 3 + c) & 7)); wr(0xb4 + c, part, 0xc0);
            wr(0x28, 0, 0xf0 | (part * 4 + c));
        }
        clock_t t0 = clock();
        for (i = 0; i < n; i++) { OPN2_Clock(&chip, b); sum += b[0] + b[1]; }
        double s = (double)(clock() - t0) / CLOCKS_PER_SEC;
        printf("C: %lld steps in %.3f s = %.0f steps/s (sum %lld)\n", n, s, n / s, sum);
        return 0;
    }
    FILE *f = fopen(argv[2], "rb"), *o = fopen(argv[3], "wb");
    if (!f || !o) { fprintf(stderr, "open failed\n"); return 2; }
    long long clocks = 0, writes = 0, reads = 0, in_sample = 0;
    int mn[2] = {32767, 32767}, mx[2] = {-32768, -32768};
    long smn[2] = {1 << 30, 1 << 30}, smx[2] = {-(1 << 30), -(1 << 30)}, acc[2] = {0, 0};
    long long total[2] = {0, 0}, cov[5] = {0,0,0,0,0};
    int op, k;
    while ((op = fgetc(f)) != EOF) {
        switch (op) {
        case 0: {
            unsigned char nb[4]; fread(nb, 1, 4, f);
            unsigned n = nb[0] | nb[1] << 8 | nb[2] << 16 | (unsigned)nb[3] << 24, i;
            for (i = 0; i < n; i++) {
                Bit16s b[2];
                OPN2_Clock(&chip, b);
                fwrite(b, 2, 2, o);
                for (k = 0; k < 2; k++) {
                    if (b[k] < mn[k]) mn[k] = b[k];
                    if (b[k] > mx[k]) mx[k] = b[k];
                    acc[k] += b[k]; total[k] += b[k];
                }
                if (++in_sample == 24) {
                    for (k = 0; k < 2; k++) { if (acc[k] < smn[k]) smn[k] = acc[k]; if (acc[k] > smx[k]) smx[k] = acc[k]; acc[k] = 0; }
                    in_sample = 0;
                }
            }
            clocks += n;
            break; }
        case 1: { int p = fgetc(f), d = fgetc(f); OPN2_Write(&chip, p, d); writes++; break; }
        case 2: { int p = fgetc(f); int v = OPN2_Read(&chip, p); fputc(v, o); reads++; cov[0] += v >> 7; cov[1] += (v >> 1) & 1; cov[2] += v & 1; break; }
        case 3: OPN2_SetTestPin(&chip, fgetc(f)); break;
        case 4: OPN2_Reset(&chip); in_sample = 0; acc[0] = acc[1] = 0; break;
        case 5: { int v = OPN2_ReadIRQPin(&chip); cov[3] += v; fputc(v, o); reads++; break; }
        case 6: { int v = OPN2_ReadTestPin(&chip); cov[4] += v; fputc(v, o); reads++; break; }
        default: fprintf(stderr, "bad op %d\n", op); return 2;
        }
    }
    fclose(o);
    printf("clocks %lld writes %lld reads %lld step min %d %d max %d %d sample min %ld %ld max %ld %ld total %lld %lld\n",
        clocks, writes, reads, mn[0], mn[1], mx[0], mx[1], smn[0], smn[1], smx[0], smx[1], total[0], total[1]);
    printf("  reads with busy %lld, timer B %lld, timer A %lld; irq high %lld; test pin high %lld\n", cov[0], cov[1], cov[2], cov[3], cov[4]);
    return 0;
}
