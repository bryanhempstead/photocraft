//! Draws a garment to a PPM on gray: `look <kind> <yaw> <out> [zoom]`, for a look while tuning.
use photocraft_mockup::{Art, Camera, Fabric, Fit, Kind, Look, Picture, Print, View, drape, render};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let arg = |i: usize| a.get(i).cloned().unwrap_or_default();
    let kind = Kind::ALL.into_iter().find(|k| k.label().to_lowercase().starts_with(&arg(1))).unwrap_or_default();
    let t = std::time::Instant::now();
    let file = std::fs::read(arg(1)).ok();
    let made = match &file {
        Some(b) => photocraft_mockup::file::read(b).or_else(|| photocraft_mockup::model::read(&arg(1), b)?.garment("Model", &Default::default())),
        None => drape::garment(kind, Fit::default()),
    };
    let Some(g) = made else { return println!("no garment") };
    println!("draped in {:?}: {} corners, {} seams", t.elapsed(), g.verts.len(), g.seams.len());
    // Rings and bars in four inks.
    let n = 512usize;
    let px: Vec<u8> = (0..n * n)
        .flat_map(|i| {
            let (x, y) = ((i % n) as f32 / n as f32 - 0.5, (i / n) as f32 / n as f32 - 0.5);
            let r = x.hypot(y);
            if r < 0.16 {
                [230, 60, 40, 255]
            } else if r < 0.22 {
                [0, 0, 0, 0]
            } else if r < 0.34 {
                [250, 190, 40, 255]
            } else if r < 0.38 {
                [0; 4]
            } else if r < 0.48 {
                [30, 90, 200, 255]
            } else {
                [0; 4]
            }
        })
        .collect();
    let pics: Vec<Picture> = Picture::new(n, n, &px).into_iter().collect();
    let print = Print::ALL[arg(5).parse::<usize>().unwrap_or(0).min(4)];
    let dark = a.get(6).is_some();
    let look = Look {
        fabric: Fabric { shade: if dark { [28, 29, 33] } else { [238, 237, 233] }, ..Default::default() },
        art: vec![Art { print, ..Default::default() }, Art { panel: "Left Sleeve".into(), at: [0.0, 6.0], width: 12.0, print, ..Default::default() }],
    };
    if arg(7) == "slides" {
        for (p, s) in g.slides(0, |p| p[0].hypot(p[1] + 28.0) < 19.0) {
            println!("{} {s:?}", g.panels[p].name);
        }
        for s in &g.seams {
            println!("{} -> {} n{}", g.panels[s.from].name, g.panels[s.to].name, s.along.len());
        }
    }
    let (w, h, view) = if arg(2) == "flat" {
        let (_, s) = render::lay_out(&g);
        let k = 1000.0 / s[0];
        (1040, (s[1] * k) as usize + 40, View::Flat { scale: k, from: [20.0, 20.0] })
    } else {
        (
            1000,
            1000,
            View::Around(Camera {
                yaw: arg(2).parse().unwrap_or(0.0),
                zoom: arg(4).parse().unwrap_or(1.0),
                pan: if arg(4) > "2".into() { [0.0, 0.45] } else { [0.0; 2] },
                ..Default::default()
            }),
        )
    };
    let t = std::time::Instant::now();
    let px = render::draw(&g, &look, &pics, &view, w, h, 2);
    println!("drawn in {:?}", t.elapsed());
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in px.chunks(4) {
        let a = u32::from(p[3]);
        out.extend((0..3).map(|k| ((u32::from(p[k]) * a + 176 * (255 - a)) / 255) as u8));
    }
    if let Err(e) = std::fs::write(arg(3), out) {
        println!("{e}");
    }
}
