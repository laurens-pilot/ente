mod chart;
mod picture;
mod vision;

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use ente_frame::{
    Panel, PanelProfile,
    image::{
        Filter, GamutMapping, Generated, Halftone, InkChoice, Precision, RenderOptions,
        render_with, render_with_target,
    },
    panel::{Frame, Ink},
};
use picture::{Outcome, Picture, decode, from_linear, sheet, shrink_linear};
use vision::{LabImage, Viewing, delta_e_2000, perceived, ssim};

const THUMBNAIL_QUALITY: u8 = 50;
const FLAT_LIMIT: f32 = 0.6;
const NEUTRAL_LIMIT: f32 = 3.0;

struct Options {
    out: PathBuf,
    office: Vec<PathBuf>,
    variants: Vec<String>,
    sheets: Vec<String>,
    panels: Vec<Panel>,
    command: String,
}

#[derive(Clone)]
struct Case {
    name: String,
    group: &'static str,
    panel: Panel,
    profile: PanelProfile,
    source: Arc<Picture>,
    reference: Arc<Picture>,
}

#[derive(Clone, Default)]
struct Scores {
    delta_e: f32,
    delta_e_p95: f32,
    halftone_error: f32,
    structure: f32,
    grain: f32,
    chroma_noise: f32,
    grey_chroma: f32,
    milliseconds: f32,
}

struct Row {
    case: String,
    group: &'static str,
    panel: Panel,
    variant: String,
    scores: Scores,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Outcome<()> {
    let options = parse(std::env::args().skip(1))?;
    fs::create_dir_all(&options.out)?;
    let cases = corpus(&options)?;
    match options.command.as_str() {
        "evaluate" => evaluate(&options, &cases),
        "time" => time(&options, &cases),
        "ab" => export_ab(&options, &cases),
        _ => Err("usage: render_lab <evaluate|time|ab> --out DIR [--office DIR]... [--variants a,b] [--sheets a,b] [--panels 13in3,7in3]".into()),
    }
}

fn parse(mut args: impl Iterator<Item = String>) -> Outcome<Options> {
    let mut options = Options {
        out: PathBuf::new(),
        office: Vec::new(),
        variants: Vec::new(),
        sheets: Vec::new(),
        panels: Panel::ALL.to_vec(),
        command: args.next().unwrap_or_default(),
    };
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let list = || value.split(',').map(str::to_owned).collect::<Vec<_>>();
        match flag.as_str() {
            "--out" => options.out = PathBuf::from(&value),
            "--office" => options.office.push(PathBuf::from(&value)),
            "--variants" => options.variants = list(),
            "--sheets" => options.sheets = list(),
            "--panels" => {
                options.panels = list()
                    .iter()
                    .map(|id| id.parse::<Panel>())
                    .collect::<Result<_, _>>()?
            }
            _ => return Err(format!("unknown option {flag}").into()),
        }
    }
    if options.out.as_os_str().is_empty() {
        return Err("--out DIR is required".into());
    }
    Ok(options)
}

#[derive(Clone, Copy)]
enum Variant {
    Fixed(RenderOptions),
    PanelDefault,
}

impl Variant {
    fn options(self, profile: &PanelProfile) -> RenderOptions {
        match self {
            Self::Fixed(options) => options,
            Self::PanelDefault => RenderOptions::for_profile(profile),
        }
    }
}

fn variants() -> Vec<(&'static str, Variant)> {
    let current = RenderOptions::legacy();
    let tuned = RenderOptions {
        halftone: Halftone::Stucki,
        chroma_weight: 1.0,
        error_limit: 0.05,
        ..current
    };
    let balanced = RenderOptions {
        ink_choice: InkChoice::Balanced,
        ..current
    };
    let fixed = [
        ("current", current),
        (
            "jjn",
            RenderOptions {
                halftone: Halftone::JarvisJudiceNinke,
                ..current
            },
        ),
        (
            "stucki",
            RenderOptions {
                halftone: Halftone::Stucki,
                ..current
            },
        ),
        (
            "sierra",
            RenderOptions {
                halftone: Halftone::Sierra,
                ..current
            },
        ),
        (
            "sierra-lite",
            RenderOptions {
                halftone: Halftone::SierraLite,
                ..current
            },
        ),
        (
            "atkinson",
            RenderOptions {
                halftone: Halftone::Atkinson,
                ..current
            },
        ),
        (
            "chroma1",
            RenderOptions {
                chroma_weight: 1.0,
                ..current
            },
        ),
        (
            "chroma4",
            RenderOptions {
                chroma_weight: 4.0,
                ..current
            },
        ),
        (
            "limit05",
            RenderOptions {
                error_limit: 0.05,
                ..current
            },
        ),
        (
            "limit30",
            RenderOptions {
                error_limit: 0.3,
                ..current
            },
        ),
        ("balanced", balanced),
        (
            "keep-hue",
            RenderOptions {
                gamut: GamutMapping::KeepHue,
                ..current
            },
        ),
        (
            "catmull",
            RenderOptions {
                filter: Filter::CatmullRom,
                ..current
            },
        ),
        (
            "lanczos",
            RenderOptions {
                filter: Filter::Lanczos3,
                ..current
            },
        ),
        (
            "sharpen05",
            RenderOptions {
                sharpen: 0.5,
                ..current
            },
        ),
        (
            "sharpen10",
            RenderOptions {
                sharpen: 1.0,
                ..current
            },
        ),
        (
            "lut17",
            RenderOptions {
                precision: Precision::Table(17),
                ..current
            },
        ),
        (
            "lut33",
            RenderOptions {
                precision: Precision::Table(33),
                ..current
            },
        ),
        (
            "stucki-c1",
            RenderOptions {
                halftone: Halftone::Stucki,
                chroma_weight: 1.0,
                ..current
            },
        ),
        ("stucki-c1-l05", tuned),
        (
            "stucki-c07-l05",
            RenderOptions {
                chroma_weight: 0.7,
                ..tuned
            },
        ),
        (
            "stucki-c05-l05",
            RenderOptions {
                chroma_weight: 0.5,
                ..tuned
            },
        ),
        (
            "fs-c1-l05",
            RenderOptions {
                halftone: Halftone::FloydSteinberg,
                ..tuned
            },
        ),
        (
            "sierra-c1-l05",
            RenderOptions {
                halftone: Halftone::Sierra,
                ..tuned
            },
        ),
        (
            "jjn-c1-l05",
            RenderOptions {
                halftone: Halftone::JarvisJudiceNinke,
                ..tuned
            },
        ),
        (
            "tuned-hue",
            RenderOptions {
                gamut: GamutMapping::KeepHue,
                ..tuned
            },
        ),
        (
            "tuned-hue-lut33",
            RenderOptions {
                gamut: GamutMapping::KeepHue,
                precision: Precision::Table(33),
                ..tuned
            },
        ),
        (
            "tuned-lut17",
            RenderOptions {
                precision: Precision::Table(17),
                ..tuned
            },
        ),
        (
            "tuned-lut33",
            RenderOptions {
                precision: Precision::Table(33),
                ..tuned
            },
        ),
        (
            "bal-stucki-l05",
            RenderOptions {
                halftone: Halftone::Stucki,
                error_limit: 0.05,
                ..balanced
            },
        ),
        (
            "bal-fs-l05",
            RenderOptions {
                error_limit: 0.05,
                ..balanced
            },
        ),
        (
            "bal-atkinson",
            RenderOptions {
                halftone: Halftone::Atkinson,
                error_limit: 0.05,
                ..balanced
            },
        ),
    ];
    let mut all: Vec<(&'static str, Variant)> = fixed
        .into_iter()
        .map(|(name, options)| (name, Variant::Fixed(options)))
        .collect();
    all.push(("default", Variant::PanelDefault));
    all
}

fn selected(options: &Options) -> Vec<(&'static str, Variant)> {
    variants()
        .into_iter()
        .filter(|(name, _)| {
            options.variants.is_empty() || options.variants.iter().any(|v| v == name)
        })
        .collect()
}

fn corpus(options: &Options) -> Outcome<Vec<Case>> {
    let hero = Arc::new(Picture::load(Path::new(
        "../web/apps/photobook/public/hero-photo.jpg",
    ))?);
    let city = Arc::new(Picture::load(Path::new(
        "../infra/ml/playground/data/singapore.jpg",
    ))?);
    let mut sharp = vec![("hero", hero), ("city", city)];
    let mut office = Vec::new();
    for directory in &options.office {
        let mut entries: Vec<PathBuf> = fs::read_dir(directory)?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.to_string_lossy().ends_with("-source.png"))
            .collect();
        entries.sort();
        for path in entries {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.trim_end_matches("-source.png").to_owned())
                .unwrap_or_default();
            office.push((name, Arc::new(Picture::load(&path)?)));
        }
    }
    let mut cases = Vec::new();
    for &panel in &options.panels {
        let profile = panel.profile();
        let chart = Arc::new(chart::chart(
            profile.width as usize,
            profile.height as usize,
        ));
        cases.push(case(
            "chart",
            "chart",
            panel,
            &profile,
            chart.clone(),
            chart,
        ));
        for (name, picture) in &mut sharp {
            cases.push(case(
                name,
                "sharp",
                panel,
                &profile,
                picture.clone(),
                picture.clone(),
            ));
            for long_edge in thumbnail_sizes(panel) {
                let thumbnail = Arc::new(picture.thumbnail(long_edge, THUMBNAIL_QUALITY)?);
                let label = format!("{name}@{long_edge}");
                cases.push(case(
                    &label,
                    "thumb",
                    panel,
                    &profile,
                    thumbnail,
                    picture.clone(),
                ));
            }
        }
        for (name, picture) in office.iter().take(office_count(panel)) {
            cases.push(case(
                name,
                "office",
                panel,
                &profile,
                picture.clone(),
                picture.clone(),
            ));
        }
    }
    Ok(cases)
}

fn thumbnail_sizes(panel: Panel) -> Vec<usize> {
    match panel {
        Panel::Spectra6In13_3 => vec![512, 720],
        Panel::Spectra6In7_3 | Panel::Mono4In26 => vec![512],
        Panel::Bwry2In9 => Vec::new(),
    }
}

fn office_count(panel: Panel) -> usize {
    match panel {
        Panel::Spectra6In13_3 => 8,
        Panel::Spectra6In7_3 => 6,
        _ => 3,
    }
}

fn case(
    name: &str,
    group: &'static str,
    panel: Panel,
    profile: &PanelProfile,
    source: Arc<Picture>,
    reference: Arc<Picture>,
) -> Case {
    Case {
        name: name.to_owned(),
        group,
        panel,
        profile: profile.clone(),
        source,
        reference,
    }
}

fn viewing(panel: Panel) -> Viewing {
    match panel {
        Panel::Spectra6In13_3 => Viewing::new(150.4, 0.5),
        Panel::Spectra6In7_3 => Viewing::new(127.8, 0.5),
        Panel::Mono4In26 => Viewing::new(219.0, 0.4),
        Panel::Bwry2In9 => Viewing::new(111.0, 0.4),
    }
}

fn evaluate(options: &Options, cases: &[Case]) -> Outcome<()> {
    let variants = selected(options);
    let rows = Mutex::new(Vec::new());
    let queue = Mutex::new(cases.iter().collect::<Vec<_>>());
    let workers = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().unwrap_or_else(PoisonError::into_inner).pop();
                    let Some(case) = next else { break };
                    if let Err(error) = evaluate_case(options, case, &variants, &rows) {
                        eprintln!("{}: {error}", case.name);
                    }
                }
            });
        }
    });
    let rows = rows.into_inner().unwrap_or_else(PoisonError::into_inner);
    write_results(&options.out, &rows, &variants)
}

fn evaluate_case(
    options: &Options,
    case: &Case,
    variants: &[(&'static str, Variant)],
    rows: &Mutex<Vec<Row>>,
) -> Outcome<()> {
    let (width, height) = (case.profile.width as usize, case.profile.height as usize);
    let palette = palette_linear(&case.profile);
    let black = palette[code_of(&case.profile, Ink::Black) as usize];
    let reference: Vec<[f32; 3]> = resized_linear(&case.reference, width, height)
        .into_iter()
        .map(|pixel| [0, 1, 2].map(|c| black[c] + (1.0 - black[c]) * pixel[c]))
        .collect();
    let viewing = viewing(case.panel);
    let seen_reference = perceived(&reference, width, height, &viewing);
    let mut tiles = vec![(
        "original".to_owned(),
        crop_tile(&from_linear(&reference, width, height)),
    )];
    let mut views = vec![(
        "original".to_owned(),
        shrink_linear(&reference, width, height, view_factor(case.panel)),
    )];
    for (name, render_options) in variants {
        let started = Instant::now();
        let (frame, target) = render_with_target(
            &mut source_of(&case.source),
            &case.profile,
            &render_options.options(&case.profile),
        )?;
        let milliseconds = started.elapsed().as_secs_f32() * 1000.0;
        let target: Vec<[f32; 3]> = target.as_chunks::<3>().0.to_vec();
        let shown = panel_linear(&frame, &palette);
        let seen = perceived(&shown, width, height, &viewing);
        let seen_target = perceived(&target, width, height, &viewing);
        let mut scores = compare(&seen, &seen_reference, &seen_target);
        scores.milliseconds = milliseconds;
        if options.sheets.iter().any(|sheet| sheet == name) {
            tiles.push((
                name.to_string(),
                crop_tile(&from_linear(&shown, width, height)),
            ));
            views.push((
                name.to_string(),
                shrink_linear(&shown, width, height, view_factor(case.panel)),
            ));
        }
        rows.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Row {
                case: case.name.clone(),
                group: case.group,
                panel: case.panel,
                variant: name.to_string(),
                scores,
            });
    }
    if tiles.len() > 1 {
        let directory = options.out.join("sheets");
        fs::create_dir_all(&directory)?;
        let stem = format!("{}-{}", case.panel.id(), case.name.replace('@', "-"));
        sheet(&tiles, tiles.len().min(4)).save(&directory.join(format!("{stem}-crop.png")))?;
        sheet(&views, views.len().min(4)).save(&directory.join(format!("{stem}-view.png")))?;
    }
    eprintln!("done {} {}", case.panel.id(), case.name);
    Ok(())
}

fn view_factor(panel: Panel) -> usize {
    match panel {
        Panel::Spectra6In13_3 => 3,
        Panel::Spectra6In7_3 | Panel::Mono4In26 => 2,
        Panel::Bwry2In9 => 1,
    }
}

fn crop_tile(picture: &Picture) -> Picture {
    let size = 300.min(picture.width).min(picture.height);
    let (x, y) = ((picture.width - size) / 2, (picture.height - size) * 2 / 5);
    let factor = if size >= 300 { 2 } else { 3 };
    picture.crop(x, y, size, size).enlarged(factor)
}

fn compare(seen: &LabImage, reference: &LabImage, target: &LabImage) -> Scores {
    let mut errors: Vec<f32> = seen
        .lab
        .iter()
        .zip(&reference.lab)
        .map(|(&a, &b)| delta_e_2000(a, b))
        .collect();
    let delta_e = errors.iter().sum::<f32>() / errors.len() as f32;
    errors.sort_by(f32::total_cmp);
    let delta_e_p95 = errors[errors.len() * 95 / 100];
    let halftone_error = seen
        .lab
        .iter()
        .zip(&target.lab)
        .map(|(&a, &b)| delta_e_2000(a, b))
        .sum::<f32>()
        / seen.lab.len() as f32;
    let lightness = |image: &LabImage| image.lab.iter().map(|lab| lab[0]).collect::<Vec<_>>();
    let structure = ssim(
        &lightness(seen),
        &lightness(reference),
        seen.width,
        seen.height,
    );
    let (grain, chroma_noise, grey_chroma) = noise(seen, target);
    Scores {
        delta_e,
        delta_e_p95,
        halftone_error,
        structure,
        grain,
        chroma_noise,
        grey_chroma,
        milliseconds: 0.0,
    }
}

fn noise(seen: &LabImage, target: &LabImage) -> (f32, f32, f32) {
    let lightness: Vec<f32> = target.lab.iter().map(|lab| lab[0]).collect();
    let squares: Vec<f32> = lightness.iter().map(|value| value * value).collect();
    let mean = vision::gaussian(&lightness, target.width, target.height, 3.0);
    let mean_square = vision::gaussian(&squares, target.width, target.height, 3.0);
    let (mut grain, mut chroma, mut grey) = ((0.0f64, 0usize), (0.0f64, 0usize), (0.0f64, 0usize));
    for index in 0..lightness.len() {
        let spread = (mean_square[index] - mean[index] * mean[index])
            .max(0.0)
            .sqrt();
        if spread > FLAT_LIMIT {
            continue;
        }
        let (shown, wanted) = (seen.lab[index], target.lab[index]);
        let dl = f64::from(shown[0] - wanted[0]);
        let dab = f64::from((shown[1] - wanted[1]).hypot(shown[2] - wanted[2]));
        grain = (grain.0 + dl * dl, grain.1 + 1);
        chroma = (chroma.0 + dab * dab, chroma.1 + 1);
        if wanted[1].hypot(wanted[2]) < NEUTRAL_LIMIT {
            grey = (grey.0 + dab * dab, grey.1 + 1);
        }
    }
    let rms = |(sum, count): (f64, usize)| {
        if count == 0 {
            f32::NAN
        } else {
            (sum / count as f64).sqrt() as f32
        }
    };
    (rms(grain), rms(chroma), rms(grey))
}

fn write_results(out: &Path, rows: &[Row], variants: &[(&'static str, Variant)]) -> Outcome<()> {
    let mut csv = String::from(
        "panel,group,case,variant,delta_e,delta_e_p95,halftone_error,ssim,grain,chroma_noise,grey_chroma,ms\n",
    );
    for row in rows {
        let s = &row.scores;
        writeln!(
            csv,
            "{},{},{},{},{:.3},{:.3},{:.3},{:.4},{:.3},{:.3},{:.3},{:.1}",
            row.panel.id(),
            row.group,
            row.case,
            row.variant,
            s.delta_e,
            s.delta_e_p95,
            s.halftone_error,
            s.structure,
            s.grain,
            s.chroma_noise,
            s.grey_chroma,
            s.milliseconds
        )?;
    }
    fs::write(out.join("results.csv"), csv)?;
    let mut groups: BTreeMap<(String, &'static str), BTreeMap<String, Vec<Scores>>> =
        BTreeMap::new();
    for row in rows {
        for group in [row.group, "all"] {
            groups
                .entry((row.panel.id().to_owned(), group))
                .or_default()
                .entry(row.variant.clone())
                .or_default()
                .push(row.scores.clone());
        }
    }
    let mut table = String::new();
    for ((panel, group), by_variant) in &groups {
        writeln!(table, "\n### {panel} {group}\n")?;
        writeln!(
            table,
            "| variant | dE00 | dE00 p95 | halftone dE | SSIM | grain L | chroma noise | grey chroma | ms |"
        )?;
        writeln!(table, "|---|---|---|---|---|---|---|---|---|")?;
        for (name, _) in variants {
            let Some(scores) = by_variant.get(*name) else {
                continue;
            };
            let mean = |pick: fn(&Scores) -> f32| {
                let values: Vec<f32> = scores.iter().map(pick).filter(|v| v.is_finite()).collect();
                values.iter().sum::<f32>() / values.len().max(1) as f32
            };
            writeln!(
                table,
                "| {name} | {:.2} | {:.2} | {:.2} | {:.4} | {:.2} | {:.2} | {:.2} | {:.0} |",
                mean(|s| s.delta_e),
                mean(|s| s.delta_e_p95),
                mean(|s| s.halftone_error),
                mean(|s| s.structure),
                mean(|s| s.grain),
                mean(|s| s.chroma_noise),
                mean(|s| s.grey_chroma),
                mean(|s| s.milliseconds)
            )?;
        }
    }
    fs::write(out.join("results.md"), &table)?;
    println!("{table}");
    Ok(())
}

fn time(options: &Options, cases: &[Case]) -> Outcome<()> {
    let Some(case) = cases
        .iter()
        .find(|case| case.panel == Panel::Spectra6In13_3 && case.name == "hero@720")
    else {
        return Err("time needs the 13in3 hero@720 case".into());
    };
    let mut report = String::from("| variant | best ms of 5 |\n|---|---|\n");
    for (name, render_options) in selected(options) {
        let best = (0..5)
            .map(|_| {
                let started = Instant::now();
                render_with(
                    &mut source_of(&case.source),
                    &case.profile,
                    &render_options.options(&case.profile),
                )
                .map(|_| started.elapsed().as_secs_f32() * 1000.0)
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .fold(f32::INFINITY, f32::min);
        writeln!(report, "| {name} | {best:.0} |")?;
    }
    fs::write(options.out.join("timing.md"), &report)?;
    println!("{report}");
    Ok(())
}

fn export_ab(options: &Options, cases: &[Case]) -> Outcome<()> {
    let variants = selected(options);
    let directory = options.out.join("ab");
    fs::create_dir_all(&directory)?;
    for case in cases
        .iter()
        .filter(|case| case.group != "thumb" || case.name.ends_with("@720"))
    {
        for (name, render_options) in &variants {
            let frame = render_with(
                &mut source_of(&case.source),
                &case.profile,
                &render_options.options(&case.profile),
            )?;
            let stem = format!(
                "{}-{}-{}",
                case.panel.id(),
                case.name.replace('@', "-"),
                name
            );
            fs::write(directory.join(format!("{stem}.bin")), &frame.bytes)?;
            let palette = palette_linear(&case.profile);
            let shown = panel_linear(&frame, &palette);
            from_linear(&shown, frame.width as usize, frame.height as usize)
                .save(&directory.join(format!("{stem}.png")))?;
        }
    }
    println!("Wrote {}", directory.display());
    Ok(())
}

fn source_of(picture: &Picture) -> Generated<impl Fn(u32, u32) -> [u8; 3] + '_> {
    Generated::new(picture.width as u32, picture.height as u32, move |x, y| {
        picture.pixel(x as usize, y as usize)
    })
}

fn palette_linear(profile: &PanelProfile) -> Vec<[f32; 3]> {
    (0..16u8)
        .map(|code| profile.preview_rgb(code).map(decode))
        .collect()
}

fn code_of(profile: &PanelProfile, ink: Ink) -> u8 {
    profile
        .palette()
        .iter()
        .find(|entry| entry.ink == ink)
        .map_or(0, |entry| entry.code)
}

fn panel_linear(frame: &Frame, palette: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let mut out = Vec::with_capacity(frame.width as usize * frame.height as usize);
    for y in 0..frame.height {
        for x in 0..frame.width {
            out.push(palette[frame.code(x, y) as usize]);
        }
    }
    out
}

fn resized_linear(picture: &Picture, width: usize, height: usize) -> Vec<[f32; 3]> {
    let (sw, sh) = (picture.width as f32, picture.height as f32);
    let target = width as f32 / height as f32;
    let (crop_x, crop_y, crop_w, crop_h) = if sw / sh > target {
        let length = sh * target;
        ((sw - length) / 2.0, 0.0, length, sh)
    } else {
        let length = sw / target;
        (0.0, (sh - length) / 2.0, sw, length)
    };
    let linear: Vec<[f32; 3]> = picture
        .rgb
        .chunks(3)
        .map(|p| [p[0], p[1], p[2]].map(decode))
        .collect();
    let horizontal = axis_weights(crop_x, crop_w, picture.width, width);
    let vertical = axis_weights(crop_y, crop_h, picture.height, height);
    let mut rows = vec![[0.0f32; 3]; picture.height * width];
    for y in 0..picture.height {
        for (x, taps) in horizontal.iter().enumerate() {
            let mut sum = [0.0; 3];
            for &(index, weight) in taps {
                let pixel = linear[y * picture.width + index];
                for c in 0..3 {
                    sum[c] += weight * pixel[c];
                }
            }
            rows[y * width + x] = sum;
        }
    }
    let mut out = vec![[0.0f32; 3]; width * height];
    for (y, taps) in vertical.iter().enumerate() {
        for x in 0..width {
            let mut sum = [0.0; 3];
            for &(index, weight) in taps {
                let pixel = rows[index * width + x];
                for c in 0..3 {
                    sum[c] += weight * pixel[c];
                }
            }
            out[y * width + x] = sum.map(|v| v.clamp(0.0, 1.0));
        }
    }
    out
}

fn axis_weights(start: f32, length: f32, source: usize, target: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = length / target as f32;
    let radius = scale.max(1.0);
    (0..target)
        .map(|index| {
            let centre = start + (index as f32 + 0.5) * scale;
            let first = (centre - radius - 0.5).floor().max(0.0) as usize;
            let last = ((centre + radius + 0.5).ceil() as usize).min(source - 1);
            let mut taps: Vec<(usize, f32)> = (first..=last)
                .map(|tap| {
                    (
                        tap,
                        (1.0 - ((tap as f32 + 0.5 - centre) / radius).abs()).max(0.0),
                    )
                })
                .filter(|(_, weight)| *weight > 0.0)
                .collect();
            let total: f32 = taps.iter().map(|(_, weight)| weight).sum();
            for tap in &mut taps {
                tap.1 /= total;
            }
            taps
        })
        .collect()
}
