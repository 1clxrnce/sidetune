# frames.py log: how smooth the slides in it were. With "scroll", how smooth a list was.
import sys

part = lambda all, p: all[min(len(all) - 1, int(len(all) * p))]
if len(sys.argv) > 2:
    lines = open(sys.argv[1], errors="replace").read().split("from here")[-1].splitlines()
    told = [l.split() for l in lines]
    paints = [list(map(int, l[1:])) for l in told if l[:1] == ["paint"] and len(l) == 6]
    ends = [int(l[1]) for l in told if l[:1] == ["flick"]]
    if not paints or not ends:
        sys.exit("nothing was scrolled")
    took = sorted(p[1] / 1000 for p in paints)
    print(f"scrolling: painted {len(paints)} times, usually {part(took, .5):.1f} ms, 95% under {part(took, .95):.1f}, longest {took[-1]:.1f}; {sum(took):.0f} ms in all")
    print("of that, usually: room {:.1f}, drawing {:.1f}, glass {:.1f} ms".format(*(part(sorted(p[i] / 1000 for p in paints), .5) for i in (2, 3, 4))))
    after = [max([p[0] - e for p in paints if 0 < p[0] - e < 650_000], default=0) / 1000 for e in ends]
    print(f"goes on after the fingers stopped: {', '.join(f'{a:.0f}' for a in after)} ms")
    sys.exit()

frames = [tuple(map(int, l.split()[1:])) for l in open(sys.argv[1], errors="replace") if l.startswith("frame ") and len(l.split()) == 3]
slides, last = [], 0
for at, took in frames:
    # (After a break it's another slide.)
    if at - last > 250_000:
        slides.append([])
    slides[-1].append((at, took))
    last = at
slides = [s for s in slides if len(s) > 3]
if not slides:
    sys.exit("no slides")
work = sorted(took / 1000 for s in slides for _, took in s)
gaps = sorted((b[0] - a[0]) / 1000 for s in slides for a, b in zip(s, s[1:]))
print(f"{len(slides)} slides, {len(work) / len(slides):.0f} frames each")
print(f"drawing a frame: usually {part(work, .5):.1f} ms, 95% under {part(work, .95):.1f}, longest {work[-1]:.1f}")
print(f"from one to the next: usually {part(gaps, .5):.1f} ms, 95% under {part(gaps, .95):.1f}, longest {gaps[-1]:.1f}, over 25 ms: {100 * sum(g > 25 for g in gaps) / len(gaps):.0f}%")
