# timed.py folder [version]: changes a copy of the source for tests. It draws as if the screen
# were sharp, says how long each frame of a slide took, and may call itself another version.
import re, sys

def change(file, was, now):
    with open(file, encoding="utf-8", newline="") as f:
        text = f.read()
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
if len(sys.argv) > 2:
    with open(f"{src}/Cargo.toml", encoding="utf-8", newline="") as f:
        version = re.search(r'^version = "(.*)"', f.read(), re.M)[1]
    # (Without asking GitHub for the checksum: it only answers a few times an hour, and its own
    # computers share that.)
    change(f"{src}/src/update.rs", 'format!("{FILES}/v{version}/{SUMS}")', '{ _ = SUMS; "http://127.0.0.1:8765/SHA256SUMS" }')
    change(f"{src}/Cargo.toml", f'\nversion = "{version}"', f'\nversion = "{sys.argv[2]}"')
