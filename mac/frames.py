# frames.py log: how smooth the slides in it were.
import sys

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
part = lambda all, p: all[min(len(all) - 1, int(len(all) * p))]
print(f"{len(slides)} slides, {len(work) / len(slides):.0f} frames each")
print(f"drawing a frame: usually {part(work, .5):.1f} ms, 95% under {part(work, .95):.1f}, longest {work[-1]:.1f}")
print(f"from one to the next: usually {part(gaps, .5):.1f} ms, 95% under {part(gaps, .95):.1f}, longest {gaps[-1]:.1f}, over 25 ms: {100 * sum(g > 25 for g in gaps) / len(gaps):.0f}%")
