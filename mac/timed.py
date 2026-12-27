# timed.py folder [version]: changes a copy of the source for tests. It draws as if the screen
# were sharp, says how long each frame of a slide took, and may call itself another version.
import re, sys

def change(file, was, now):
    with open(file, encoding="utf-8", newline="") as f:
        text = f.read().replace("\r\n", "\n")
    assert text.count(was) == 1, (file, was, text.count(was))
    with open(file, "w", encoding="utf-8", newline="") as f:
        f.write(text.replace(was, now))

src = sys.argv[1]
change(f"{src}/src/mac.rs", "fold(1.0, f64::max)", "fold(2.0, f64::max)")
change(f"{src}/src/app/mac.rs", "fn ring(id: usize) {", """fn ring(id: usize) {
    struct Timed(std::time::Instant, usize);
    impl Drop for Timed {
        fn drop(&mut self) {
            if self.1 == FRAMES {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
                eprintln!("frame {} {}", now.as_micros(), self.0.elapsed().as_micros());
            }
        }
    }
    let _timed = Timed(std::time::Instant::now(), id);""")
# And how long painting the panel took.
change(f"{src}/src/app/mac.rs", "pub(super) fn paint_now(app: &App) {", """pub(super) fn paint_now(app: &App) {
    struct Paint(std::time::Instant, Cell<[u128; 3]>);
    impl Paint {
        fn lap(&self, i: usize) {
            let mut laps = self.1.get();
            laps[i] = self.0.elapsed().as_micros();
            self.1.set(laps);
        }
    }
    impl Drop for Paint {
        fn drop(&mut self) {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
            let [made, drawn, clear] = self.1.get();
            eprintln!("paint {} {} {made} {} {} ", now.as_micros(), self.0.elapsed().as_micros(), drawn - made, clear - drawn);
        }
    }
    let paint = Paint(std::time::Instant::now(), Cell::default());""")
change(f"{src}/src/app/mac.rs", "    app.paint_on(&mut c, false);\n", "    paint.lap(0);\n    app.paint_on(&mut c, false);\n    paint.lap(1);\n")
change(f"{src}/src/app/mac.rs", "    mac::glaze(glass);\n", "    paint.lap(2);\n    mac::glaze(glass);\n")
if len(sys.argv) > 2:
    with open(f"{src}/Cargo.toml", encoding="utf-8", newline="") as f:
        version = re.search(r'^version = "(.*)"', f.read(), re.M)[1]
    # (Without asking GitHub for the checksum: it only answers a few times an hour, and its own
    # computers share that.)
    change(f"{src}/src/update.rs", 'format!("{FILES}/v{version}/{SUMS}")', '{ _ = SUMS; "http://127.0.0.1:8765/SHA256SUMS" }')
    change(f"{src}/Cargo.toml", f'\nversion = "{version}"', f'\nversion = "{sys.argv[2]}"')
