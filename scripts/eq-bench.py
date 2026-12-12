#!/usr/bin/env python3
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""Bench for the Output chain engine (docs/eq.md). Silent: it builds a throwaway virtual sink and
virtual microphone in their own PipeWire client, runs one chain conf (as tbased writes it)
between them, and checks:

  1. the response PipeWire gives equals the response computed from the conf's coefficients
     (a sweep through the chain, deconvolved);
  2. the CPU the chain's client uses while it processes noise;
  3. what a live parameter change (pw-cli set-param) does to a steady tone (clicks).

It never touches the DAC, a speaker, the player or any level. Needs python3-numpy, pw-cat,
pw-link, pw-cli and pw-dump on the machine it runs on (the Pi).

  python3 scripts/eq-bench.py CHAIN.conf          CHAIN.conf: a conf for chain id "test"
"""
import json, math, os, re, subprocess, sys, tempfile, time
import numpy as np

RATE = 48000
NULL_CONF = """context.properties = { log.level = 0 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-rt args = { rt.prio = 20 } flags = [ ifexists nofail ] }
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-loopback
    args = {
      node.description = "Output chain bench"
      audio.position = [ FL FR ]
      capture.props = { node.name = "tbase-test-null" media.class = "Audio/Sink" priority.session = 1 node.always-process = true }
      playback.props = { node.name = "tbase-test-mic" media.class = "Audio/Source" }
    } }
]
"""


def sh(*a, **k):
    return subprocess.run(a, capture_output=True, text=True, **k)


def peak_coef(f, q, g):
    A = 10 ** (g / 40); w = math.pi * f / (RATE / 2); al = math.sin(w) / (2 * q); k = math.cos(w)
    b = [1 + al * A, -2 * k, 1 - al * A]; a = [1 + al / A, -2 * k, 1 - al / A]
    return [b[0] / a[0], b[1] / a[0], b[2] / a[0], a[1] / a[0], a[2] / a[0]]


def parse_conf(text):
    """Coefficients of the left channel's slots and the gain stage from a chain conf."""
    slots = []
    for i in range(20):
        m = re.search(r"name = bl%d label = bq_raw.*?b0 = (\S+) b1 = (\S+) b2 = (\S+) a0 = \S+ a1 = (\S+) a2 = (\S+)" % i, text)
        slots.append([float(x) for x in m.groups()])
    mult = float(re.search(r'name = gl label = linear control = \{ "Mult" = (\S+)', text).group(1))
    return slots, mult


def resp(slots, mult, f):
    w = 2 * np.pi * f / RATE
    z1 = np.exp(-1j * w); z2 = z1 * z1
    h = np.full_like(z1, mult, dtype=complex)
    for b0, b1, b2, a1, a2 in slots:
        h = h * (b0 + b1 * z1 + b2 * z2) / (1 + a1 * z1 + a2 * z2)
    return 20 * np.log10(np.abs(h))


def sweep(secs=6.0, f1=20.0, f2=20000.0):
    n = int(secs * RATE); t = np.arange(n) / RATE; L = math.log(f2 / f1)
    x = np.sin(2 * math.pi * f1 * secs / L * (np.exp(t / secs * L) - 1))
    fade = int(0.02 * RATE)
    x[:fade] *= 0.5 - 0.5 * np.cos(np.pi * np.arange(fade) / fade)
    x[-fade:] *= 0.5 + 0.5 * np.cos(np.pi * np.arange(fade) / fade)
    inv = x[::-1] * np.exp(-t / secs * L)
    size = 1 << int(np.ceil(np.log2(2 * n)))
    pk = np.abs(np.fft.irfft(np.fft.rfft(x, size) * np.fft.rfft(inv, size), size)).max()
    return x, inv / pk


def play(path, target, rec_path, secs, rec_target="tbase-test-mic"):
    # pw-cat in raw mode only reads and writes "-" (a file name is silently ignored).
    rec = subprocess.Popen(["pw-cat", "-r", "--raw", "--format", "f32", "--channels", "2", "--rate", str(RATE), "--target", rec_target, "-"], stdout=open(rec_path, "wb"), stderr=subprocess.DEVNULL)
    time.sleep(0.8)
    p = subprocess.Popen(["pw-cat", "-p", "--raw", "--format", "f32", "--channels", "2", "--rate", str(RATE), "--target", target, "-"], stdin=open(path, "rb"), stderr=subprocess.DEVNULL)
    return rec, p


def stereo(x):
    return np.stack([x, x], 1).astype("<f4").tobytes()


def cpu_ticks(pid):
    f = open("/proc/%d/stat" % pid).read().rsplit(")", 1)[1].split()
    return int(f[11]) + int(f[12])


def main():
    conf = open(os.path.abspath(sys.argv[1])).read().replace("tbase-oc-test", "tbase-bench-test")
    # Not a tbase-oc-* node: tbased owns the links of those, and would take down the bench's.
    work = tempfile.mkdtemp(prefix="eqbench-")
    conf_path = work + "/chain.conf"
    open(conf_path, "w").write(conf)
    open(work + "/null.conf", "w").write(NULL_CONF)
    procs = []
    try:
        for c in (work + "/null.conf", conf_path):
            procs.append(subprocess.Popen(["taskset", "-c", "0-2", "pipewire", "-c", c], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        for _ in range(50):
            ports = sh("pw-link", "-i").stdout + sh("pw-link", "-o").stdout
            if "tbase-bench-test:playback_FL" in ports and "tbase-bench-test.out:output_FL" in ports and "tbase-test-null:playback_FL" in ports and "tbase-test-mic:capture_FL" in ports:
                break
            time.sleep(0.2)
        else:
            sys.exit("nodes did not appear:\n" + ports)
        for ch in ("FL", "FR"):
            r = sh("pw-link", "tbase-bench-test.out:output_" + ch, "tbase-test-null:playback_" + ch)
            if r.returncode:
                sys.exit("link failed: " + r.stderr)
        chain_pid = procs[1].pid
        print("chain client pid", chain_pid)

        # 1. response
        x, inv = sweep()
        lead = np.zeros(int(0.5 * RATE)); tail = np.zeros(int(1.5 * RATE))
        sig = np.concatenate([lead, x * 0.1, tail])
        open(work + "/sweep.raw", "wb").write(stereo(sig))
        rec, p = play(work + "/sweep.raw", "tbase-bench-test", work + "/rec.raw", 0)
        p.wait(); time.sleep(0.5); rec.terminate(); rec.wait()
        y = np.frombuffer(open(work + "/rec.raw", "rb").read(), "<f4").reshape(-1, 2)[:, 0].astype(float)
        print("recorded %.1f s, peak %.1f dBFS" % (len(y) / RATE, 20 * np.log10(max(abs(y).max(), 1e-9))))
        size = 1 << int(np.ceil(np.log2(len(y) + len(inv))))
        ir = np.fft.irfft(np.fft.rfft(y, size) * np.fft.rfft(inv, size), size)
        pk = int(np.argmax(np.abs(ir[len(inv) // 2:]))) + len(inv) // 2
        seg = ir[pk - 96: pk + int(0.4 * RATE)].copy()
        taper = len(seg) // 4
        seg[-taper:] *= 0.5 + 0.5 * np.cos(np.pi * np.arange(taper) / taper)
        S = np.fft.rfft(seg, 1 << 17); fr = np.fft.rfftfreq(1 << 17, 1 / RATE)
        grid = np.geomspace(40, 16000, 80)
        got = []
        for g in grid:
            m = (fr >= g / 2 ** (1 / 24)) & (fr <= g * 2 ** (1 / 24))
            got.append(10 * np.log10(np.mean(np.abs(S[m]) ** 2)))
        got = np.array(got)
        slots, mult = parse_conf(conf)
        want = resp(slots, mult, grid)
        d = got - want; d -= np.median(d)
        print("response through PipeWire vs the conf's coefficients, 40 Hz to 16 kHz: max deviation %.3f dB, rms %.3f dB" % (abs(d).max(), math.sqrt((d ** 2).mean())))
        print("  gain at 1 kHz from the conf %.2f dB; arrival of the sweep peak %.2f ms after it was sent (this includes the recorder's start)" % (resp(slots, mult, np.array([1000.0]))[0], (pk - (len(inv) - 1) - len(lead)) / RATE * 1000))
        w = int(np.argmax(abs(d)))
        print("  worst point: %.0f Hz, measured %+.2f dB, computed %+.2f dB" % (grid[w], got[w] - np.median(got - want), want[w]))
        for f in (100, 1000, 8000):
            i = int(np.argmin(abs(grid - f)))
            print("  %5.0f Hz: measured %+6.2f dB   computed %+6.2f dB" % (grid[i], got[i] - np.median(got - want), want[i]))

        # 2. CPU
        noise = (np.random.RandomState(1).randn(RATE * 12) * 0.05).clip(-0.5, 0.5)
        open(work + "/noise.raw", "wb").write(stereo(noise))
        rec, p = play(work + "/noise.raw", "tbase-bench-test", work + "/rec2.raw", 0)
        time.sleep(2)
        t0, w0 = cpu_ticks(chain_pid), time.time()
        main_pw = [int(q) for q in sh("pgrep", "-x", "pipewire").stdout.split() if int(q) not in (procs[0].pid, procs[1].pid)]
        m0 = {q: cpu_ticks(q) for q in main_pw}
        time.sleep(8)
        t1, w1 = cpu_ticks(chain_pid), time.time()
        hz = os.sysconf("SC_CLK_TCK")
        print("chain client CPU while processing stereo noise: %.2f %% of one core (40 biquads, delay, gain)" % ((t1 - t0) / hz / (w1 - w0) * 100))
        for q in main_pw:
            print("  pipewire pid %d: %.2f %%" % (q, (cpu_ticks(q) - m0[q]) / hz / (w1 - w0) * 100))
        p.wait(); rec.terminate(); rec.wait()

        # 3. live change clicks
        ids = {o["info"]["props"].get("node.name"): o["id"] for o in json.loads(sh("pw-dump").stdout) if o.get("type") == "PipeWire:Interface:Node"}
        nid = ids["tbase-bench-test"]
        t = np.arange(RATE * 8) / RATE
        tone = 0.25 * np.sin(2 * np.pi * 1000 * t)
        open(work + "/tone.raw", "wb").write(stereo(tone))
        rec, p = play(work + "/tone.raw", "tbase-bench-test", work + "/rec3.raw", 0)
        time.sleep(2.0)
        t_change = []
        for g in (6.0, -6.0, 3.0, -3.0, 6.0, -6.0):
            c = peak_coef(800.0, 2.0, g)
            names = ["b0", "b1", "b2", "a1", "a2"]
            params = " ".join('"bl0:%s" %.10f' % (n, v) for n, v in zip(names, c))
            sh("pw-cli", "set-param", str(nid), "Props", "{ params = [ %s ] }" % params)
            t_change.append(time.time())
            time.sleep(0.5)
        p.wait(); time.sleep(0.3); rec.terminate(); rec.wait()
        z = np.frombuffer(open(work + "/rec3.raw", "rb").read(), "<f4").reshape(-1, 2)[:, 0].astype(float)
        d2 = np.abs(z[2:] - 2 * z[1:-1] + z[:-2])
        steady = d2[int(1.2 * RATE): int(1.8 * RATE)]
        print("live parameter change (800 Hz bell, 6 changes, tone 1 kHz at -12 dBFS):")
        print("  steady-state |second difference| max %.5f (sine A=0.25: %.5f)" % (steady.max(), 0.25 * (2 * math.pi * 1000 / RATE) ** 2))
        print("  over the whole run, max %.5f  -> %s" % (d2[int(1.0 * RATE):-int(0.5 * RATE)].max(), "no audible discontinuity expected" if d2[int(1.0 * RATE):-int(0.5 * RATE)].max() < steady.max() * 3 else "a step at each change (PipeWire resets the filter state): apply on release, not while dragging"))

        # 4. latency of the chain: one player stream feeds the chain with its right channel and the
        # speaker directly with its left channel, so both reach the microphone from one clock.
        sh("pw-cli", "set-param", str(nid), "Props", '{ params = [ "dl:Delay (s)" 0.0 "dr:Delay (s)" 0.0 ] }')
        imp = np.zeros(RATE * 3); imp[RATE:RATE + 3] = [0.5, -0.5, 0.5]
        open(work + "/imp.raw", "wb").write(stereo(imp))
        rec = subprocess.Popen(["pw-cat", "-r", "--raw", "--format", "f32", "--channels", "2", "--rate", str(RATE), "--target", "tbase-test-mic", "-"], stdout=open(work + "/rec4.raw", "wb"), stderr=subprocess.DEVNULL)
        time.sleep(0.8)
        pl = subprocess.Popen(["pw-cat", "-p", "--raw", "--format", "f32", "--channels", "2", "--rate", str(RATE), "--target", "0", "-P", "{ node.name = lat-player node.autoconnect = false }", "-"], stdin=open(work + "/imp.raw", "rb"), stderr=subprocess.DEVNULL)
        for _ in range(40):
            if "lat-player:output_FL" in sh("pw-link", "-o").stdout:
                break
            time.sleep(0.05)
        links = [("lat-player:output_FL", "tbase-test-null:playback_FR"), ("lat-player:output_FR", "tbase-bench-test:playback_FL")]
        # the chain's own left output already goes to the left input of the speaker
        for a, b in links:
            r = sh("pw-link", a, b)
            if r.returncode:
                print("  latency test: link failed", a, b, r.stderr.strip())
        pl.wait(); time.sleep(0.5); rec.terminate(); rec.wait()
        w = np.frombuffer(open(work + "/rec4.raw", "rb").read(), "<f4").reshape(-1, 2).astype(float)
        direct, via = w[:, 1], w[:, 0]
        i_d = int(np.argmax(np.abs(direct))); i_c = int(np.argmax(np.abs(via)))
        print("latency: the chain adds %d samples (%.2f ms at 48 kHz) over the direct path (delay set to 0; the 20 EQ slots here are the sample chain's)" % (i_c - i_d, (i_c - i_d) / RATE * 1000))
    finally:
        for q in procs:
            q.terminate()
        for q in procs:
            try:
                q.wait(5)
            except Exception:
                q.kill()
        subprocess.run(["rm", "-rf", work])


main()
