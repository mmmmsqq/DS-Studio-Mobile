//! Read a ZIP with Honeydew's reader and report errors (a debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("usage: zipcheck <file.zip>");
    let bytes = std::fs::read(&path).expect("read");
    println!("bytes {}", bytes.len());
    match honeydew::zip::read(&bytes, 512 << 20) {
        Ok(entries) => {
            println!("OK, {} entries", entries.len());
            for e in entries.iter().take(3) {
                println!("  {}", e.path);
            }
        }
        Err(e) => println!("ERR: {e}"),
    }
}
