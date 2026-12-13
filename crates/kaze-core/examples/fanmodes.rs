//! Diagnostic: try four ways of putting an image on the fan LCDs, 10 s each.
//! Each way shows its own number "N-N" so the person watching can tell which
//! one worked: 1 sync stream, 2 app-sync mode + stream, 3 firmware test mode,
//! 4 static JPEG (what kazed does).
use std::time::{Duration, Instant};

use kaze_core::ipc::{request, Request};
use kaze_core::{discover, identify_fan_lcds, open, render, Kind};

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter("info,lianli_transport=info").init();
    println!("pause kazed: {:?}", request(&Request::IdentifyScreens { seconds: 90 }).is_ok());
    std::thread::sleep(Duration::from_secs(2));
    let font = render::load_font()?;
    let mut found = discover()?;
    identify_fan_lcds(&mut found);
    let mut devs = Vec::new();
    for info in found.into_iter().filter(|d| d.kind == Kind::FanLcd) {
        devs.push(open(info)?);
    }
    let size = devs.first().and_then(|d| d.lcd_size()).unwrap_or((400, 400));
    let card = |n: u8| render::identify_card(size, &font, n, n);
    for d in &mut devs {
        let m = d.tl_mode()?;
        println!("{} mode before: {:02x?}", d.info.usb_path, m);
    }

    let stream = |devs: &mut Vec<kaze_core::Device>, jpeg: &[u8]| {
        let t = Instant::now();
        let mut errs = 0;
        while t.elapsed() < Duration::from_secs(10) {
            for d in devs.iter_mut() {
                if d.stream_jpeg(jpeg).is_err() {
                    errs += 1;
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        errs
    };

    println!("1: sync stream");
    let j = card(1)?;
    println!("   errors: {}", stream(&mut devs, &j));

    println!("2: app-sync mode + stream");
    for d in &mut devs {
        println!("   control reply: {:02x?}", d.tl_lcd_control(4, 50).map(|r| r.into_iter().take(12).collect::<Vec<_>>()));
    }
    let j = card(2)?;
    println!("   errors: {}", stream(&mut devs, &j));

    println!("3: firmware test mode");
    for d in &mut devs {
        println!("   control reply: {:02x?}", d.tl_lcd_control(6, 50).map(|r| r.into_iter().take(12).collect::<Vec<_>>()));
    }
    std::thread::sleep(Duration::from_secs(10));

    println!("4: static JPEG + show JPEG");
    let j = card(4)?;
    for d in &mut devs {
        let r = d.show_jpeg(&j);
        println!("   {}: {:?}", d.info.usb_path, r);
    }
    std::thread::sleep(Duration::from_secs(10));
    for d in &mut devs {
        let m = d.tl_mode()?;
        println!("{} mode after: {:02x?}", d.info.usb_path, m);
    }
    Ok(())
}
