fn main() {
    let font = kaze_core::render::load_font().unwrap();
    let j = kaze_core::render::identify_card((400, 400), &font, 2, 1).unwrap();
    std::fs::write(std::env::args().nth(1).unwrap(), &j).unwrap();
    println!("{} bytes", j.len());
}
