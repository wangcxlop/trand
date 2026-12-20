use eframe::egui;
use nokhwa::{
    Camera,
    pixel_format::RgbFormat,
    utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType},
};
use std::{
    sync::mpsc::{self, Receiver, SyncSender, TrySendError},
    time::{Duration, Instant},
};

pub fn render(ticket: &str) -> Option<egui::ColorImage> {
    let code = qrcode::QrCode::new(ticket).ok()?;
    let n = code.width();
    let mut out = egui::ColorImage::new([n + 8, n + 8], egui::Color32::WHITE);
    for y in 0..n {
        for x in 0..n {
            if code[(x, y)] == qrcode::Color::Dark {
                out[(x + 4, y + 4)] = egui::Color32::BLACK;
            }
        }
    }
    Some(out)
}

fn decode(img: image::GrayImage) -> Option<String> {
    rqrr::PreparedImage::prepare(img)
        .detect_grids()
        .into_iter()
        .filter_map(|g| g.decode().ok().map(|(_, s)| s))
        .find(|s| s.starts_with("trand-pair1-") && s.len() <= 1024)
}

pub enum Scan {
    Preview(egui::ColorImage),
    Found(String),
    Failed,
}

fn capture(tx: &SyncSender<Scan>) -> anyhow::Result<()> {
    let target = CameraFormat::new_from(640, 480, FrameFormat::MJPEG, 30);
    let format = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(target));
    let mut cam = Camera::new(CameraIndex::Index(0), format)?;
    cam.open_stream()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        let frame = cam.frame()?.decode_image::<RgbFormat>()?;
        if let Some(ticket) = decode(image::imageops::grayscale(&frame)) {
            let _ = tx.send(Scan::Found(ticket));
            return Ok(());
        }
        let preview = egui::ColorImage::from_rgb(
            [frame.width() as usize, frame.height() as usize],
            frame.as_raw(),
        );
        if let Err(TrySendError::Disconnected(_)) = tx.try_send(Scan::Preview(preview)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(70));
    }
    anyhow::bail!("timeout")
}

pub fn scan() -> Receiver<Scan> {
    let (tx, rx) = mpsc::sync_channel(1);
    nokhwa::nokhwa_initialize(move |granted| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            if !granted || capture(&tx).is_err() {
                let _ = tx.send(Scan::Failed);
            }
        });
    });
    rx
}

#[tokio::test]
async fn qr_round_trip() {
    use trand_core::nearby::{self, Action, Event, Vault};
    struct Empty;
    impl Vault for Empty {
        fn load(&self) -> anyhow::Result<Option<Vec<u8>>> {
            Ok(None)
        }
        fn save(&self, _: &[u8]) -> anyhow::Result<()> {
            unreachable!()
        }
    }
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    let (send, mut tickets) = tokio::sync::mpsc::channel(1);
    tx.send(Action::Show).await.unwrap();
    let run = nearby::run(
        Some(std::net::Ipv4Addr::LOCALHOST.into()),
        std::sync::Arc::new(Empty),
        rx,
        |event| {
            if let Event::Qr { ticket } = event {
                send.try_send(ticket).unwrap();
            }
        },
    );
    let value = tokio::select! {
        result = run => panic!("lobby ended before issuing ticket: {:?}", result.err()),
        ticket = tickets.recv() => ticket.unwrap(),
        _ = tokio::time::sleep(Duration::from_secs(10)) => panic!("ticket timeout"),
    };
    let im = render(&value).unwrap();
    let gray = image::GrayImage::from_fn(im.width() as u32 * 6, im.height() as u32 * 6, |x, y| {
        image::Luma([im[((x / 6) as usize, (y / 6) as usize)].r()])
    });
    assert_eq!(decode(gray), Some(value));
}
