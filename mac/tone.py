# tone.py folder: changes a copy of the source for tests. Every song is a quiet tone, because
# YouTube often turns GitHub's computers away. It also says when it hears about other speakers.
import sys

def change(file, was, now):
    with open(file, encoding="utf-8", newline="") as f:
        text = f.read().replace("\r\n", "\n")
    assert text.count(was) == 1, (file, was, text.count(was))
    with open(file, "w", encoding="utf-8", newline="") as f:
        f.write(text.replace(was, now))

src = sys.argv[1]
change(f"{src}/src/yt.rs", "pub fn resolve(id: &str) -> Result<Audio> {\n", """pub fn resolve(id: &str) -> Result<Audio> {
    if !id.is_empty() {
        return Ok(Audio { pieces: vec![(0.0, "tone".into())], secs: 200.0, loud_db: 0.0 });
    }
""")
change(f"{src}/src/yt.rs", "pub fn fetch(url: &str) -> Result<Vec<u8>> {\n", """pub fn fetch(url: &str) -> Result<Vec<u8>> {
    if url == "tone" {
        return Ok(vec![0; 64]);
    }
""")
change(f"{src}/src/stream.rs", "    pub fn source(self: &Arc<Buf>, at: Duration) -> Result<Box<dyn Source + Send>> {\n", """    pub fn source(self: &Arc<Buf>, at: Duration) -> Result<Box<dyn Source + Send>> {
    if self.secs == 200.0 {
        return Ok(Box::new(rodio::source::SineWave::new(440.0).amplify(0.1).take_duration(Duration::from_secs(200).saturating_sub(at))));
    }
""")
app = open(f"{src}/src/app.rs", encoding="utf-8", newline="").read().replace("\r\n", "\n")
for was in ["            Event::AudioLost => self.audio_lost(),", "            Event::AudioLost => self.speakers_changed(),"]:
    if was in app:
        change(f"{src}/src/app.rs", was, was.replace("=> ", '=> {\n                eprintln!("    (it heard about it)");\n                ').replace("(),", "();\n            }"))
