# Security policy

## Reporting a vulnerability

Please report security problems privately through GitHub:
**[Report a vulnerability](https://github.com/tessera-emu/tessera/security/advisories/new)**
(Security tab → "Report a vulnerability"). Don't open a public issue.

Include what you found, how to reproduce it (a crafted file is ideal), and
the platform. You'll get a reply within a week. Fixes are developed in a
private advisory and credited to you unless you prefer otherwise.

## What counts

Tessera opens files from untrusted sources, so the most important class
of bug is a crafted file that crashes or misbehaves outside the emulated
machine:

- Game files and archives (`.zip` handling, ROM headers, cartridge mapping)
- Save states, battery saves and firmware files
- Config files

A game misbehaving *inside* the emulation (wrong graphics, a hang) is a
normal bug; please use the issue tracker for those.

## Supported versions

Tessera has no releases yet. Fixes go to `main`.
