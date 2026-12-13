//! Diagnostic: pause kazed's fan screens, then open each fan LCD, log its
//! mode, send an identify card, and reopen to log the mode again.
use kaze_core::ipc::{request, Request};
use kaze_core::{discover, identify_fan_lcds, open, render, Kind};

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter("debug,lianli_transport=info").init();
    let stream = std::env::args().nth(1).as_deref() == Some("stream");
    println!("pause: {:?}", request(&Request::IdentifyScreens { seconds: 40 }).map(|r| format!("{r:?}")));
    std::thread::sleep(std::time::Duration::from_secs(2));
    let font = render::load_font()?;
    let mut found = discover()?;
    identify_fan_lcds(&mut found);
    let fans: Vec<_> = found.into_iter().filter(|d| d.kind == Kind::FanLcd).collect();
    if stream {
        let mut devs = Vec::new();
        for info in fans {
            let Some((port, idx)) = info.chain_slot else { continue };
            let dev = open(info)?;
            let jpeg = render::identify_card(dev.lcd_size().unwrap_or((400, 400)), &font, port, idx + 1)?;
            devs.push((dev, jpeg, port, idx + 1));
        }
        println!("streaming the cards for 15 s — look at the fans now");
        let t = std::time::Instant::now();
        let mut n = 0;
        while t.elapsed().as_secs() < 15 {
            for (dev, jpeg, port, fan) in &mut devs {
                if let Err(e) = dev.stream_jpeg(jpeg) {
                    println!("   port {port} fan {fan}: {e:#}");
                }
            }
            n += 1;
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        println!("done: {n} frames per fan");
        return Ok(());
    }
    for info in fans {
        let Some((port, idx)) = info.chain_slot else { continue };
        let fan = idx + 1;
        println!("── port {port} fan {fan} [{}]", info.usb_path);
        let mut dev = open(info)?;
        let size = dev.lcd_size().unwrap_or((400, 400));
        let jpeg = render::identify_card(size, &font, port, fan)?;
        println!("   size {size:?}, card {} bytes, show: {:?}", jpeg.len(), dev.show_jpeg(&jpeg));
    }
    Ok(())
}
