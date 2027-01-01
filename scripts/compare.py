#!/usr/bin/env python3
"""Compare terminals: run this inside each of them, with the same grid, and compare the files.

    kitanitty -e python3 scripts/compare.py /tmp/kitanitty.json

Times are in ms, from the first byte written to the reply to a query sent after the data. They cover
parsing and decoding, not the display. Tests that a terminal does not support are left out."""

import base64, json, os, random, select, sys, time, tty

out = sys.argv[1]
fd = 0
tty.setraw(fd)


def w(b):
    m = memoryview(b)
    while m:
        m = m[os.write(1, m[:65536]) :]


def wait(end, limit=60):
    r = b""
    t = time.time()
    while not r.endswith(end):
        if time.time() - t > limit:
            return None
        if select.select([fd], [], [], 1)[0]:
            r += os.read(fd, 4096)
    return r


def run(b, end=b"R", tail=b"\x1b[6n"):
    a = time.perf_counter()
    w(b + tail)
    r = wait(end)
    return (time.perf_counter() - a) * 1e3 if r else None


time.sleep(1.5)
sz = os.get_terminal_size()
res = {"grid": [sz.columns, sz.lines]}


def rep(s, n=16 << 20):
    s = s.encode()
    return s * (n // len(s))


T = {
    "ascii": rep("The quick brown fox jumps over the lazy dog and runs away again\r\n"),
    "sgr": rep(
        "\x1b[38;2;255;128;64;48;2;20;24;32mINFO\x1b[0m rendering frame 12345 ok\r\n"
    ),
    "cjk": rep("吾輩は猫である名前はまだ無いどこで生れたか頓と見当がつかぬ\r\n"),
    "tui": rep(
        "\x1b[12;5H\x1b[K\x1b[1mname\x1b[22m value\x1b[40G│\x1b[7;60H\x1b[36m42%\x1b[39m\x1b[3X"
    ),
}
for k, b in T.items():
    run(b)
    res[k] = [run(b) for _ in range(7)]
w(b"\x1b[0m\x1b[2J\x1b[H")
res["dsr"] = [run(b"") for _ in range(300)]
# Kitty graphics: 1080p RGB, new pixels each time, answered with OK.
w(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c")
r = wait(b"c", 5)
if r and b"OK" in r:
    v = []
    for n in range(12):
        d = base64.b64encode(bytes([n * 9, 50, 90]) * (1920 * 1080))
        p = []
        for i in range(0, len(d), 4096):
            h = b"a=T,f=24,s=1920,v=1080,i=7,C=1," if i == 0 else b""
            p.append(
                b"\x1b_G"
                + h
                + b"m=%d;" % (i + 4096 < len(d))
                + d[i : i + 4096]
                + b"\x1b\\"
            )
        v.append(run(b"".join(p)))
    res["kitty_direct"] = v[2:]
    v = []
    for n in range(12):
        name = "ktcmp%d_%d" % (os.getpid(), n)
        with open("/dev/shm/" + name, "wb") as f:
            f.write(bytes([n * 7, 90, 30]) * (1920 * 1080))
        v.append(
            run(
                b"\x1b_Ga=T,t=s,f=24,s=1920,v=1080,i=8,C=1;"
                + base64.b64encode(name.encode())
                + b"\x1b\\"
            )
        )
        try:
            os.unlink("/dev/shm/" + name)
        except OSError:
            pass
    res["kitty_shm"] = v[2:]
w(b"\x1b[c")
r = wait(b"c", 5)
if r and b"4" in r[3:-1].split(b";"):
    v = []
    for n in range(23):
        rnd = random.Random(n)
        L = [b'\x1b[H\x1bP0;1q"1;1;960;576']
        L += [
            b"#%d;2;%d;%d;%d" % (i, i * 6, (i * 17 + n) % 100, 99 - i * 6)
            for i in range(16)
        ]
        for y in range(96):
            for c in range(16):
                L.append(
                    b"#%d" % c
                    + b"?" * (c * 60)
                    + bytes(rnd.choices(range(64, 127), k=60))
                    + b"$"
                )
            L.append(b"-")
        v.append(run(b"".join(L) + b"\x1b\\"))
    res["sixel"] = v[3:]
json.dump(res, open(out, "w"))
