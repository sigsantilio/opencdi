// Writes our cartridge ROM image: cartrom vmpeg|impeg <file>
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let impeg = match a.first().map(String::as_str) {
        Some("vmpeg") => false,
        Some("impeg") => true,
        _ => panic!("usage: cartrom vmpeg|impeg <file>"),
    };
    let rom = sysrom::rom::build(impeg).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(a.get(1).expect("file"), rom).expect("write");
}
