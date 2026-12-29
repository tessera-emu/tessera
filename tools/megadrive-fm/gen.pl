#!/usr/bin/perl
# Writes the fourteen scripts of register writes that tools/compare-megadrive-fm.sh
# runs through Nuked-OPN2 and through Tessera's port of it: gen.pl <folder>.
# The same every time: its own xorshift32 with a fixed seed for each script.
# What a script holds is in harness.c's first lines.
use strict; use warnings;
my $dir = shift or die;
my ($fh, $rng);
sub rnd { $rng ^= ($rng << 13) & 0xFFFFFFFF; $rng ^= $rng >> 17; $rng ^= ($rng << 5) & 0xFFFFFFFF; return $rng; }
sub r { return rnd() % $_[0]; }
sub begin { my ($name, $seed) = @_; open($fh, '>:raw', "$dir/$name.bin") or die; $rng = $seed; }
sub ck { print $fh pack('CV', 0, $_[0]) if $_[0] > 0; }
sub w { print $fh pack('CCC', 1, $_[0], $_[1] & 0xff); }
sub rd { print $fh pack('CC', 2, $_[0]); }
sub pin { print $fh pack('CC', 3, $_[0]); }
sub rst { print $fh pack('C', 4); }
sub irq { print $fh pack('C', 5); }
sub tpin { print $fh pack('C', 6); }
my ($GA, $GD) = (2, 30);
sub reg { my ($part, $reg, $v) = @_; w($part * 2, $reg); ck($GA); w($part * 2 + 1, $v); ck($GD); }
my @OPS = (0, 8, 4, 12);   # operators 1 to 4, as register offsets
# one channel's operator register: channel 0..5, operator 0..3
sub opreg { my ($ch, $op, $base, $v) = @_; reg(int($ch / 3), $base + $OPS[$op] + $ch % 3, $v); }
sub chreg { my ($ch, $base, $v) = @_; reg(int($ch / 3), $base + $ch % 3, $v); }
sub freq { my ($ch, $block, $fnum) = @_; chreg($ch, 0xa4, ($block << 3) | ($fnum >> 8)); chreg($ch, 0xa0, $fnum & 0xff); }
sub kon { my ($ch, $ops) = @_; reg(0, 0x28, ($ops << 4) | ($ch % 3) | (int($ch / 3) << 2)); }
sub patch {
    my ($ch, %p) = @_;
    for my $op (0 .. 3) {
        opreg($ch, $op, 0x30, (($p{dt}[$op] // 0) << 4) | ($p{mul}[$op] // 1));
        opreg($ch, $op, 0x40, $p{tl}[$op] // ($op == 3 ? 0 : 0x20));
        opreg($ch, $op, 0x50, (($p{ks}[$op] // 0) << 6) | ($p{ar}[$op] // 31));
        opreg($ch, $op, 0x60, (($p{am}[$op] // 0) << 7) | ($p{dr}[$op] // 8));
        opreg($ch, $op, 0x70, $p{sr}[$op] // 4);
        opreg($ch, $op, 0x80, (($p{sl}[$op] // 3) << 4) | ($p{rr}[$op] // 8));
        opreg($ch, $op, 0x90, $p{ssg}[$op] // 0);
    }
    freq($ch, $p{block} // 4, $p{fnum} // 0x269);
    chreg($ch, 0xb0, (($p{fb} // 0) << 3) | ($p{alg} // 0));
    chreg($ch, 0xb4, (($p{pan} // 3) << 6) | (($p{ams} // 0) << 4) | ($p{pms} // 0));
}
sub statuses { rd($_) for 0 .. 3; irq(); }
my @FN = (0x269, 0x28d, 0x2b4, 0x2dd, 0x309, 0x337, 0x7ff, 0x001);

# 1. Every algorithm with every feedback, on all six channels.
begin('s01_algos', 0x1234567);
for my $alg (0 .. 7) { for my $fb (0 .. 7) {
    for my $ch (0 .. 5) {
        patch($ch, alg => $alg, fb => $fb, block => 2 + $ch, fnum => $FN[($ch + $alg) % 6], mul => [1 + ($ch & 1), 2, 1, 1 + ($fb & 3)],
            tl => [0x10 + $ch * 2, 0x18, 0x14, 0x04], dr => [10, 12, 9, 11], sr => [5, 6, 4, 7], sl => [2, 4, 1, 3], rr => [9, 10, 11, 12]);
    }
    kon($_, 0xf) for 0 .. 5;
    ck(24 * 500);
    kon($_, 0x0) for 0 .. 5;
    ck(24 * 150);
} }

# 2. Operator parameters.
begin('s02_ops', 0x2345678);
patch($_, alg => 4 + ($_ & 3), fb => $_, block => 1 + $_, fnum => $FN[$_]) for 0 .. 5;
# TL
for my $tl (0 .. 127) { opreg($_, ($tl + $_) & 3, 0x40, $tl) for 0 .. 5; kon($_, 0xf) for 0 .. 5; ck(24 * 40); kon($_, 0) for 0 .. 5; ck(24 * 20); }
patch($_, alg => 7, block => 1 + $_, fnum => $FN[$_]) for 0 .. 5;
# AR with KS, at every block (the key code changes the rate)
for my $ar (0 .. 31) { for my $ks (0 .. 3) {
    for my $ch (0 .. 5) { opreg($ch, $_, 0x50, ($ks << 6) | $ar) for 0 .. 3; freq($ch, ($ch + $ar) & 7, $FN[($ch + $ks) & 7]); }
    kon($_, 0xf) for 0 .. 5; ck(24 * (($ar < 8) ? 400 : 120)); kon($_, 0) for 0 .. 5; ck(24 * 60);
} }
# DR, SR, RR and SL: every value, with the others at both ends
for my $round (0 .. 3) {
    for my $v (0 .. 31) {
        for my $ch (0 .. 5) { for my $op (0 .. 3) {
            opreg($ch, $op, 0x50, (($v & 3) << 6) | (31, 31, 30, 18)[$round]);
            opreg($ch, $op, 0x60, ($round == 0) ? $v : (0, 31, 31, 14)[$round]);
            opreg($ch, $op, 0x70, ($round == 1) ? $v : (0, 0, 31, 9)[$round]);
            opreg($ch, $op, 0x80, ($round == 2) ? (($v & 15) << 4) | ($v >> 1) : ($round == 3) ? ((15 - ($v & 15)) << 4) | ($v & 15) : (($ch + $op) & 15) << 4 | 15 * ($v & 1));
        } }
        kon($_, 0xf) for 0 .. 5; ck(24 * 300); kon($_, 0) for 0 .. 5; ck(24 * 200);
    }
}
# MUL and DT
patch($_, alg => 7, block => $_ + 2, fnum => $FN[$_ + 2], sr => [0, 0, 0, 0], dr => [0, 0, 0, 0]) for 0 .. 5;
for my $mul (0 .. 15) { for my $dt (0 .. 7) {
    for my $ch (0 .. 5) { opreg($ch, $_, 0x30, ((($dt + $_) & 7) << 4) | (($mul + $ch) & 15)) for 0 .. 3; }
    kon($_, 0xf) for 0 .. 5; ck(24 * 90); kon($_, 0) for 0 .. 5; ck(24 * 30);
} }
# Every block with fnum at its ends and with detune (the detune's clamp at high key codes)
for my $block (0 .. 7) { for my $fn (0, 1, 0x37f, 0x380, 0x3ff, 0x400, 0x47f, 0x480, 0x57f, 0x580, 0x7ff) { 
    for my $ch (0 .. 5) { freq($ch, ($block + $ch) & 7, $fn); opreg($ch, $_, 0x30, ((($ch + $_ + $block) & 7) << 4) | (15, 1, 0, 2)[$_]) for 0 .. 3; }
    kon($_, 0xf) for 0 .. 5; ck(24 * 60); kon($_, 0) for 0 .. 5; ck(24 * 20);
} }

# 3. SSG-EG: all eight shapes (and the eight with the enable bit clear), at slow and fast rates.
begin('s03_ssgeg', 0x3456789);
for my $rates ([31, 20, 18, 12, 2], [28, 26, 24, 14, 5], [31, 31, 31, 15, 0], [20, 14, 0, 8, 8], [31, 0, 0, 0, 3]) {
    my ($ar, $dr, $sr, $rr, $sl) = @$rates;
    for my $shape (0 .. 15) {
        for my $ch (0 .. 5) {
            patch($ch, alg => ($ch == 5) ? 4 : 7, fb => $ch, block => 3 + ($ch & 3), fnum => $FN[$ch], tl => [0, 4, 8, 2],
                ar => [$ar, $ar, 31, $ar], dr => [$dr, $dr + ($dr < 31), $dr, $dr], sr => [$sr, $sr, $sr + ($sr < 31), $sr], rr => [$rr, $rr, $rr, 15 - $rr], sl => [$sl, $sl, 15, $sl ^ 8],
                ssg => [($shape + $ch) & 15, $shape, ($shape + 8) & 15, ($shape + 2 * $ch) & 15]);
        }
        kon($_, 0xf) for 0 .. 5; ck(24 * 1500);
        kon($_, 0x5) for 0 .. 5; ck(24 * 200);     # two operators released while the others go on
        kon($_, 0xf) for 0 .. 5; ck(24 * 300);
        # the shape changed while the note plays
        for my $ch (0 .. 5) { opreg($ch, $_, 0x90, ($shape * 3 + $_ + 9) & 15) for 0 .. 3; }
        ck(24 * 300);
        kon($_, 0) for 0 .. 5; ck(24 * 300);
    }
}

# 4. LFO: every frequency, with every AMS and FMS.
begin('s04_lfo', 0x456789a);
for my $lf (0 .. 7) {
    for my $round (0 .. 5) {
        for my $ch (0 .. 5) {
            my $n = $round * 6 + $ch;   # 0..35: AMS 0-3, FMS 0-7 and four more
            patch($ch, alg => $n & 7, fb => ($n >> 2) & 7, block => ($n + $lf) & 7, fnum => ($n & 1) ? 0x7ff - $n * 13 : $FN[$ch], ams => $n & 3, pms => ($n >> 2) & 7,
                am => [1, $n & 1, 1, ($n >> 1) & 1], tl => [0x10, 0x10, 0x10, 0], dr => [0, 3, 0, 2], sr => [0, 0, 0, 1], pan => 1 + $n % 3);
        }
        reg(0, 0x22, 0x08 | $lf);
        kon($_, 0xf) for 0 .. 5;
        ck(24 * (2400, 1800, 1600, 1500, 1400, 1100, 400, 300)[$lf] * 2);
        reg(0, 0x22, $lf);            # off: the counter clears
        ck(24 * 100);
        reg(0, 0x22, 0x08 | ($lf ^ 7));
        ck(24 * 300);
        kon($_, 0) for 0 .. 5; ck(24 * 100);
    }
}
reg(0, 0x22, 0);

# 5. Channel 3's own frequencies, and CSM with timer A.
begin('s05_ch3_csm', 0x56789ab);
for my $pass (0 .. 3) {
    patch($_, alg => ($pass * 2 + $_) & 7, fb => 3 + $pass, block => 3, fnum => $FN[$_], rr => [15, 14, 13, 12], dr => [6, 7, 8, 9], sl => [1, 2, 3, 4]) for 0 .. 5;
    # every channel's A8 to AE registers, though only the first half's count
    for my $part (0, 1) { for my $i (0 .. 2) { reg($part, 0xac + $i, ((2 + $i + $pass) << 3) | (1 + $i)); reg($part, 0xa8 + $i, 0x40 * ($i + 1) + $pass * 17 + $part * 5); } }
    for my $mode (0x00, 0x40, 0x80, 0xc0) {
        for my $ta (0x3ff, 0x3f0, 0x380, 0x200, 0x3fe) {
            reg(0, 0x24, $ta >> 2); reg(0, 0x25, $ta & 3);
            reg(0, 0x27, $mode | 0x15);      # load A, enable A, reset A
            kon($_, 0xf) for (0, 1, 3, 4, 5);
            kon(2, ($ta & 0x10) ? 0xf : 0x0);
            for (1 .. 6) { ck(24 * 60 + $_); statuses(); }
            reg(0, 0xa8 + $_, r(256)) for 0 .. 2;
            for (1 .. 6) { ck(24 * 40 + $_ * 5); statuses(); reg(0, 0x27, $mode | 0x15) if $_ & 1; }
            kon($_, 0) for 0 .. 5;
            ck(24 * 80);
            reg(0, 0x27, $mode);             # timer stopped, mode kept
            ck(24 * 40);
        }
    }
}
reg(0, 0x27, 0);

# 6. Both timers, their flags and the reset bits, with the status and the interrupt pin watched.
begin('s06_timers', 0x6789abc);
for my $ta (0, 1, 0x155, 0x2aa, 0x300, 0x3c0, 0x3f8, 0x3fd, 0x3fe, 0x3ff) {
    reg(0, 0x24, $ta >> 2); reg(0, 0x25, $ta & 3);
    for my $ctl (0x01, 0x05, 0x04, 0x15, 0x05, 0x10, 0x00, 0x14, 0x05) {
        reg(0, 0x27, $ctl);
        my $n = ($ta > 0x300) ? 40 : 12;
        for (1 .. $n) { ck(24 * (1 + r(40)) + r(24)); statuses(); }
    }
    # a full run to the overflow from any value, watched every sample
    reg(0, 0x27, 0x30); reg(0, 0x27, 0x05);
    for (1 .. (0x400 - $ta) + 4) { ck(24); rd(0); irq(); }
    reg(0, 0x27, 0x15); ck(7); rd(0); irq();
}
for my $tb (0, 1, 0x80, 0xc8, 0xf0, 0xfc, 0xfe, 0xff) {
    reg(0, 0x26, $tb);
    for my $ctl (0x02, 0x0a, 0x08, 0x2a, 0x0a, 0x20, 0x00, 0x28, 0x0a, 0x0f, 0x3f, 0x0f) {
        reg(0, 0x27, $ctl);
        my $n = ($tb >= 0xf0) ? 30 : 8;
        for (1 .. $n) { ck(24 * (1 + r(300)) + r(24)); statuses(); }
    }
    reg(0, 0x27, 0x30); reg(0, 0x27, 0x0a);
    for (1 .. (0x100 - $tb) * 16 + 20) { ck(24); rd(0); irq(); }
}
# both at once, with the registers rewritten while they run
for (1 .. 3000) {
    my $k = r(8);
    if ($k == 0) { reg(0, 0x24, r(256)); } elsif ($k == 1) { reg(0, 0x25, r(4)); } elsif ($k == 2) { reg(0, 0x26, 0xc0 + r(64)); }
    elsif ($k < 6) { reg(0, 0x27, r(256)); }
    ck(r(24 * 50)); statuses();
}
reg(0, 0x27, 0x30);

# 7. The DAC: every value, enabled and not, at every panning, alone and over a playing channel 6.
begin('s07_dac', 0x789abcd);
patch($_, alg => 7, block => 4, fnum => $FN[$_]) for 0 .. 5;
for my $pass (0 .. 7) {
    chreg(5, 0xb4, ($pass & 3) << 6);
    kon(5, ($pass & 4) ? 0xf : 0); kon(2, ($pass & 4) ? 0xf : 0);
    reg(0, 0x2b, ($pass & 1) ? 0x80 : 0x7f);      # only bit 7 counts
    for my $v (0 .. 255) { reg(0, 0x2a, $v); ck(24 * 2 + ($v & 7)); }
    reg(0, 0x2b, 0x80);
    for my $v (0 .. 255) { reg(0, 0x2a, 255 - $v); ck(24 + ($v % 5)); }
    # as a sample player writes it: data after data with no address between, a few steps apart
    w(0, 0x2a); ck(3);
    for (1 .. 2000) { w(1, r(256)); ck(1 + r(60)); }
    # the test bit that gives the DAC its ninth bit
    for my $t (0x08, 0x00, 0x08) { reg(0, 0x2c, $t); for my $v (0, 1, 0x7f, 0x80, 0x81, 0xff) { reg(0, 0x2a, $v); ck(48); } }
    reg(0, 0x2c, 0);
    # written through the second half's ports: no DAC there
    reg(1, 0x2a, 0x00); reg(1, 0x2b, 0x00); ck(48);
}
reg(0, 0x2b, 0);

# 8. Key on and off: every operator mask, the six channels and the two bad numbers, and fast retriggers.
begin('s08_keys', 0x89abcde);
patch($_, alg => ($_ * 3) & 7, fb => 7 - $_, block => 2 + $_, fnum => $FN[$_], ar => [31, 28, 24, 20], rr => [15, 8, 4, 1], dr => [12, 10, 8, 6], sl => [5, 4, 3, 2]) for 0 .. 5;
for my $v (0 .. 255) { reg(0, 0x28, $v); ck(24 * 20 + ($v % 24)); }
for my $gap (1 .. 80) {
    for my $ch (0 .. 5) { kon($ch, 0xf); ck($gap); kon($ch, 0); ck($gap * 2 % 37); kon($ch, 0xf); ck($gap * 5); }
    kon($_, 0) for 0 .. 5; ck(24 * 30);
}
# written raw, with nothing waited for
w(0, 0x28); ck(2);
for (1 .. 20000) { w(1, (r(16) << 4) | r(8)); ck(1 + r(r(4) ? 6 : 200)); }
# attack rates below the level where a retrigger meets a running attack
for my $ar (2 .. 31) {
    for my $ch (0 .. 5) { opreg($ch, $_, 0x50, (($ch & 3) << 6) | $ar) for 0 .. 3; }
    for (1 .. 6) { kon($_, 0xf) for 0 .. 5; ck(24 * (3 + r(40))); kon($_, r(16)) for 0 .. 5; ck(24 * r(10) + r(24)); }
}

# 9. The busy flag and the status, read at every step after a write, on every port.
begin('s09_busy', 0x9abcdef);
reg(0, 0x26, 0xfe); reg(0, 0x24, 0xff); reg(0, 0x27, 0x0f);
for my $port (0 .. 3) {
    for my $ga (0 .. 5) {
        ck(48 + $ga);
        w($port & 2, 0x30 + $ga); ck($ga); w($port | 1, 0x11);
        for (1 .. 45) { rd($_ & 3) if $ga & 1; rd($port); ck(1); rd(0); irq(); }
        # a second data write while the first still has the chip busy
        w($port | 1, 0x22); for (1 .. 10) { ck(1); rd($port); } w($port | 1, 0x33); for (1 .. 50) { ck(1); rd($port); rd(3 - $port); }
        # an address write alone does not make it busy
        w($port & 2, 0x40); for (1 .. 40) { ck(1); rd($port); }
    }
}
# the status held by a port that gives none, and its fade: longer than 300,000 steps with no read of port 0
reg(0, 0x27, 0x3f); ck(24 * 300); rd(0); rd(1);
for (1 .. 70) { ck(5000); rd(1 + $_ % 3); }
rd(0); ck(10); rd(2);
for (1 .. 8) { ck(299990 + $_ * 3); rd(1); rd(2); rd(0); }

# 10. The bus: both address ports and both data ports in every pairing, as a 68000 or a Z80 writes them, down to no steps between.
begin('s10_bus', 0xabcdef1);
patch($_, alg => 4, block => 4, fnum => $FN[$_]) for 0 .. 5;
kon($_, 0xf) for 0 .. 5;
for my $ga (0 .. 8) { for my $gd (0 .. 8) {
    for my $ap (0, 2) { for my $dp (1, 3) {
        for my $regn (0x22, 0x27, 0x28, 0x2a, 0x30, 0x41, 0x52, 0x6c, 0x7d, 0x8e, 0x93, 0xa0, 0xa5, 0xa9, 0xae, 0xb1, 0xb6, 0x05, 0x10, 0x2f, 0xff) {
            w($ap, $regn); ck($ga); w($dp, r(256)); ck($gd); rd(0);
        }
        ck(24 * 3);
    } }
} }
# data with no address before it; two addresses; an address under 0x10 (the SSG's, no FM write follows); data repeated for one address
for (1 .. 4000) {
    my $k = r(6);
    if ($k == 0) { w(1 + 2 * r(2), r(256)); }
    elsif ($k == 1) { w(2 * r(2), r(256)); ck(r(4)); w(2 * r(2), r(256)); ck(r(4)); w(1 + 2 * r(2), r(256)); }
    elsif ($k == 2) { w(2 * r(2), r(16)); ck(r(30)); w(1 + 2 * r(2), r(256)); }
    elsif ($k == 3) { w(0, 0xa4 + r(3)); ck(2 + r(30)); w(1, r(64)); ck(r(40)); w(0, 0xa0 + r(3)); ck(r(30)); w(1, r(256)); }
    elsif ($k == 4) { w(2 * r(2), 0x30 + r(0x70)); ck(r(3)); for (1 .. 1 + r(5)) { w(1 + 2 * r(2), r(256)); ck(r(26)); } }
    else { w(r(4), r(256)); w(r(4), r(256)); }    # two writes in one step: the second wins
    ck(r(60)); rd(r(4));
}
# the frequency's high byte latch: A4 for one channel, A0 for another
for (1 .. 500) { my ($a, $b) = (r(6), r(6)); chreg($a, 0xa4, r(64)); chreg($b, 0xa0, r(256)); chreg($a, 0xac, r(64)); chreg($b, 0xa8, r(256)); ck(24 * 4); }

# 11. The test registers 0x21 and 0x2C, bit by bit and together, with the test data read back and the test pin.
begin('s11_test', 0xbcdef12);
patch($_, alg => $_ + 2, fb => 6, block => 3 + ($_ & 3), fnum => $FN[$_], dr => [9, 9, 9, 9], sr => [3, 3, 3, 3], ams => 3, pms => 7, am => [1, 1, 1, 1]) for 0 .. 5;
reg(0, 0x22, 0x0f);
kon($_, 0xf) for 0 .. 5;
for my $regn (0x21, 0x2c) {
    for my $v ((map { 1 << $_ } 0 .. 7), 0, 0xc0, 0x41, 0xc1, 0x50, 0xd0, 0x60, 0xa0, 0x24, 0x18, 0x06, 0xff, 0) {
        reg(0, $regn, $v);
        for my $t (0 .. 60) { ck(1 + ($t % 5) * 7); rd($t & 3); tpin(); irq(); pin($t & 1) if $t % 7 == 0; }
        reg(0, 0x27, 0x3f) if $v == 4; reg(0, 0x2a, 0x55) if $v == 8;
        ck(24 * 40);
        kon($_, 0xf * (($v >> $_) & 1)) for 0 .. 5;
    }
}
# both together, with the DAC and the pin
for my $i (0 .. 1500) {
    reg(0, 0x21, r(256)) if r(3) == 0;
    reg(0, 0x2c, r(256)) if r(3) == 0;
    reg(0, 0x2a, r(256)) if r(4) == 0; reg(0, 0x2b, r(256)) if r(6) == 0;
    reg(0, 0x22, r(16)) if r(9) == 0; reg(0, 0x27, r(256)) if r(9) == 0;
    kon(r(6), r(16)) if r(4) == 0;
    pin(r(2)) if r(5) == 0;
    for (0 .. r(12)) { ck(1 + r(40)); rd(r(4)); tpin(); }
    ck(r(24 * 30));
    reg(0, 0x21, 0), reg(0, 0x2c, 0) if r(10) == 0;
}
reg(0, 0x21, 0); reg(0, 0x2c, 0); pin(0);

# 12. Registers at random, written as a program would (address, then data), with random waits and reads.
begin('s12_fuzz_regs', 0xcdef123);
for my $i (1 .. 300000) {
    my $part = r(2); my $k = r(20); my $regn;
    if ($k < 12) { $regn = 0x30 + r(0x70); } elsif ($k < 16) { $regn = 0xa0 + r(0x18); } elsif ($k < 19) { $regn = 0x20 + r(16); $part = 0 if r(8); } else { $regn = r(256); }
    my $v = r(256);
    $v = (r(16) << 4) | r(8) if $regn == 0x28;
    $v &= 0x3f if ($regn == 0x21 || $regn == 0x2c) && r(4);      # mostly keep the test bits that silence everything off
    $v = 0 if ($regn == 0x21 || $regn == 0x2c) && r(3) == 0;
    w($part * 2, $regn); ck(r(4) ? 1 + r(4) : r(40)); w($part * 2 + 1, $v); ck(r(3) ? r(50) : r(8) ? r(600) : r(6000));
    rd(r(4)) if r(6) == 0; irq() if r(40) == 0; tpin() if r(200) == 0; pin(r(2)) if r(500) == 0;
    rst() if r(60000) == 0;
}

# 13. Anything at all on any port, a few steps apart.
begin('s13_fuzz_raw', 0xdef1234);
for my $i (1 .. 400000) {
    w(r(4), r(256)); ck(r(5) ? r(12) : r(120));
    rd(r(4)) if r(8) == 0;
    rst() if r(100000) == 0;
}

# 14. Random whole patches played as notes: music-like, long enough for envelopes to run through.
begin('s14_fuzz_notes', 0xef12345);
for my $i (1 .. 2500) {
    my $ch = r(6);
    my $inst = r(4) == 0;
    patch($ch, alg => r(8), fb => r(8), block => r(8), fnum => r(0x800), pan => r(4), ams => r(4), pms => r(8),
        dt => [map { r(8) } 0 .. 3], mul => [map { r(16) } 0 .. 3], tl => [map { r(3) ? r(0x30) : r(128) } 0 .. 3], ks => [map { r(4) } 0 .. 3],
        ar => [map { $inst ? 31 : r(32) } 0 .. 3], am => [map { r(2) } 0 .. 3], dr => [map { r(32) } 0 .. 3], sr => [map { r(32) } 0 .. 3],
        sl => [map { r(16) } 0 .. 3], rr => [map { r(16) } 0 .. 3], ssg => [map { r(3) ? 0 : r(16) } 0 .. 3]);
    reg(0, 0x22, r(16)) if r(10) == 0;
    reg(0, 0x27, (r(4) << 6) | r(64)) if r(15) == 0;
    reg(0, 0x24, r(256)) if r(15) == 0;
    kon($ch, r(5) ? 0xf : r(16));
    ck(24 * r(600));
    kon(r(6), 0) if r(2);
    ck(24 * r(100) + r(24));
    statuses() if r(4) == 0;
}
close($fh);
