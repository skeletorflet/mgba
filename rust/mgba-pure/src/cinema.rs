//! The `--cinema` test runner, ported from `src/platform/test/cinema-main.c`.
//!
//! The runner walks a directory tree, finds every compatible `test.*` file, runs it on the pure
//! Rust cores and compares the frames the software renderers produce against the recorded PNG
//! baselines. Each test directory may hold a `config.ini`; the runner merges the configs from
//! the base directory down to the test directory so deeper values override shallower ones.
//!
//! # Config
//!
//! `[testinfo]` holds the test parameters read by the C runner:
//!
//! | Key | Meaning |
//! | --- | --- |
//! | `skip` | Frames to run before the first comparison (default 0). |
//! | `frames` | Number of frames to compare (default 3600). |
//! | `fail` | `1` marks the test as an expected failure (`xfail`). |
//! | `ignore` | Nonzero marks the test as skipped. |
//! | `input` | `frame:mask,...` input schedule; the mask is the GBA key bitmask, which is also the Game Boy key order (`A`=0, `B`=1, `Select`=2, `Start`=3, `Right`=4, `Left`=5, `Up`=6, `Down`=7). |
//!
//! `[ports.cinema]` holds core settings: `gb.model=SGB|SGB2|MGB|CGB|AGB` and
//! `sgb.borders=0|1`. Like the C runner's `mCoreConfigInit(&core->config, "cinema")`, the port
//! section is applied to the core; a global (sectionless) key is also accepted as a fallback.
//!
//! # Expected failures
//!
//! The C runner compares `baseline_NNNN.png` first. If that fails and `fail=1`, it compares
//! `xbaseline_NNNN.png` as well:
//!
//! * primary differs, xbaseline matches or is missing → `xfail` (success);
//! * primary differs, xbaseline differs → `fail` (a real regression);
//! * primary matches → `xpass` (reported, but not a failure);
//! * missing/mismatched primary baseline without `fail=1` → `fail`.
//!
//! Only `fail` and `error` make the process exit nonzero, matching `CInemaTask`.
//!
//! # Video logs
//!
//! `test.mvl` files are mVideoLog recordings replayed by [`crate::video_log`]: the embedded
//! savestate seeds the renderer's memory and registers, then one frame's packet run is
//! consumed per [`CinemaCore::run_frame`]. The log ends at its footer; the C player rewinds
//! there and its restored frame counter stops the comparison loop, which this runner mirrors
//! with the boolean return of `run_frame`. Game Boy logs use the GB player's packet sink and
//! honour `sgb.borders` (enabled by default, like `GBVideoReset`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::cell::RefCell;

use feature_video_log::Platform;
use gb_core::{CoreCallbacks, CoreOptions, GbCore};
use gb_machine::RendererHandle;
use gb_software_renderer as sw;

use crate::gba::CinemaMachine;
use crate::video_log::{GbVideoLogCinema, VideoLogCinema};
use crate::{MemoryPlatform, NullRumble, NullStream, RenderStats, SoftwareRenderer, VecFile};
use crate::LocalSync;

/// The frame source the comparison loop drives.
trait CinemaCore {
    /// Runs one frame; `false` when the source has no more frames to replay.
    fn run_frame(&mut self) -> bool;
    fn set_keys(&mut self, keys: u32);
    fn frame_counter(&self) -> u32;
    /// The visible frame size, in pixels, after the last frame.
    fn frame_size(&self) -> (usize, usize);
    /// The visible frame, tightly packed at [`Self::frame_size`].
    fn capture(&self) -> Result<Vec<u32>, String>;
}

/// A Game Boy machine wired for the cinema runner.
struct GbCinema {
    core: GbCore,
    renderer: RendererHandle,
}

impl GbCinema {
    fn new(rom: Vec<u8>, config: &Config) -> Result<Self, String> {
        let mut core = GbCore::with_platform(Box::new(MemoryPlatform));
        core.set_av_stream(Some(Box::new(NullStream)));
        core.add_core_callbacks(CoreCallbacks {
            video_frame_started: true,
            video_frame_ended: true,
            ..CoreCallbacks::default()
        });
        // The C runner never sets `skipBios`; `GBReset` already skips the BIOS when no BIOS file
        // is loaded, and a second skip would re-run it against the model it just downgraded.
        core.set_options(CoreOptions::default());
        if !core.init() {
            return Err("core initialisation failed".to_owned());
        }

        // `_GBCoreLoadConfig`: the port section is copied into the core config before the reset
        // picks the model. Cinema only sets these keys, so no other options are forwarded.
        for key in [
            "gb.model",
            "sgb.model",
            "cgb.model",
            "cgb.hybridModel",
            "cgb.sgbModel",
        ] {
            if let Some(value) = config.core.get(key) {
                core.config_mut().set_value(key, Some(value));
            }
        }
        if let Some(borders) = config.core_bool("sgb.borders")? {
            let Some(mut system) = core.system_mut() else {
                return Err("core has no machine after init".to_owned());
            };
            system.video.sgb_borders = borders;
            drop(system);
            core.config_mut()
                .set_value("sgb.borders", Some(if borders { "1" } else { "0" }));
        }

        let renderer = {
            let Some(mut system) = core.system_mut() else {
                return Err("core has no machine after init".to_owned());
            };
            let model = sw::GbModel(system.model.0);
            let borders = system.video.sgb_borders;
            system.set_renderer(Box::new(SoftwareRenderer::new(
                model,
                borders,
                Rc::new(RefCell::new(RenderStats::default())),
            )));
            system.renderer_handle()
        };
        core.set_sync(Some(Box::new(LocalSync)));
        core.set_rumble(Some(Box::new(NullRumble)));

        if !core.load_rom(Box::new(VecFile::new(rom))) {
            return Err("failed to load ROM".to_owned());
        }
        core.reset();

        Ok(Self { core, renderer })
    }
}

impl CinemaCore for GbCinema {
    fn run_frame(&mut self) -> bool {
        self.core.run_frame();
        true
    }

    fn set_keys(&mut self, keys: u32) {
        self.core.set_keys(keys);
    }

    fn frame_counter(&self) -> u32 {
        self.core.frame_counter()
    }

    fn frame_size(&self) -> (usize, usize) {
        let (width, height) = self.core.current_video_size();
        (width as usize, height as usize)
    }

    fn capture(&self) -> Result<Vec<u32>, String> {
        let (width, height) = self.frame_size();
        let mut pixels = vec![0; width * height];
        crate::gb_capture_frame(&self.renderer, &mut pixels, width, height)?;
        Ok(pixels)
    }
}

impl CinemaCore for CinemaMachine {
    fn run_frame(&mut self) -> bool {
        CinemaMachine::run_frame(self);
        true
    }

    fn set_keys(&mut self, keys: u32) {
        CinemaMachine::set_keys(self, keys);
    }

    fn frame_counter(&self) -> u32 {
        CinemaMachine::frame_counter(self)
    }

    fn frame_size(&self) -> (usize, usize) {
        (
            gba_core::GBA_VIDEO_HORIZONTAL_PIXELS as usize,
            gba_core::GBA_VIDEO_VERTICAL_PIXELS as usize,
        )
    }

    fn capture(&self) -> Result<Vec<u32>, String> {
        Ok(CinemaMachine::capture(self))
    }
}

impl CinemaCore for VideoLogCinema {
    fn run_frame(&mut self) -> bool {
        VideoLogCinema::run_frame(self)
    }

    fn set_keys(&mut self, _keys: u32) {
        // A video log replays recorded renderer traffic; the recording has no CPU to drive.
    }

    fn frame_counter(&self) -> u32 {
        VideoLogCinema::frame_counter(self)
    }

    fn frame_size(&self) -> (usize, usize) {
        VideoLogCinema::frame_size(self)
    }

    fn capture(&self) -> Result<Vec<u32>, String> {
        Ok(VideoLogCinema::capture(self))
    }
}

impl CinemaCore for GbVideoLogCinema {
    fn run_frame(&mut self) -> bool {
        GbVideoLogCinema::run_frame(self)
    }

    fn set_keys(&mut self, _keys: u32) {
        // A video log replays recorded renderer traffic; the recording has no CPU to drive.
    }

    fn frame_counter(&self) -> u32 {
        GbVideoLogCinema::frame_counter(self)
    }

    fn frame_size(&self) -> (usize, usize) {
        GbVideoLogCinema::frame_size(self)
    }

    fn capture(&self) -> Result<Vec<u32>, String> {
        Ok(GbVideoLogCinema::capture(self))
    }
}

/// The merged `config.ini` values for one test.
#[derive(Debug, Default)]
struct Config {
    /// `[testinfo]` values.
    testinfo: HashMap<String, String>,
    /// `[ports.cinema]` (and sectionless) values, the ones `mCoreConfig` sees for this port.
    core: HashMap<String, String>,
}

impl Config {
    /// Merges `path` into this config; missing files are ignored, deeper files are merged later
    /// so their values win.
    fn merge_file(&mut self, path: &Path) -> Result<(), String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
        };
        let mut section = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[') {
                if let Some(end) = rest.find(']') {
                    section = rest[..end].to_owned();
                }
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            match section.as_str() {
                "testinfo" => {
                    self.testinfo.insert(key.to_owned(), value.to_owned());
                }
                "ports.cinema" | "" => {
                    self.core.insert(key.to_owned(), value.to_owned());
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn uint(&self, key: &str) -> Result<Option<u32>, String> {
        match self.testinfo.get(key) {
            None => Ok(None),
            Some(value) => value
                .parse()
                .map(Some)
                .map_err(|_| format!("invalid {key} value: {value}")),
        }
    }

    fn core_bool(&self, key: &str) -> Result<Option<bool>, String> {
        match self.core.get(key) {
            None => Ok(None),
            Some(value) => value
                .parse::<i64>()
                .map(|value| Some(value != 0))
                .map_err(|_| format!("invalid {key} value: {value}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Pass,
    Fail,
    XFail,
    XPass,
    Error,
    Skip,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::XFail => "xfail",
            Self::XPass => "xpass",
            Self::Error => "error",
            Self::Skip => "skip",
        }
    }
}

/// One discovered test.
struct Test {
    name: String,
    directory: PathBuf,
    rom: PathBuf,
    kind: TestKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TestKind {
    GameBoy,
    GameBoyAdvance,
    VideoLog(Platform),
}

struct Outcome {
    status: Status,
    failed_frames: u32,
    total_frames: u32,
    failed_pixels: u64,
    total_pixels: u64,
    distance: u64,
    note: Option<String>,
}

impl Outcome {
    fn new(status: Status, note: Option<String>) -> Self {
        Self {
            status,
            failed_frames: 0,
            total_frames: 0,
            failed_pixels: 0,
            total_pixels: 0,
            distance: 0,
            note,
        }
    }
}

/// Runs every test found under `base`, printing one line per test and a final summary.
pub(crate) fn run(base: &str) -> ExitCode {
    let base = resolve_base(base);
    match run_inner(&base) {
        Ok(summary) => {
            println!(
                "cinema: {} tests: {} passed, {} failed, {} errors, {} xfail, {} xpass, {} skipped",
                summary.total,
                summary.passed,
                summary.failed,
                summary.errors,
                summary.xfail,
                summary.xpass,
                summary.skipped
            );
            if summary.failed == 0 && summary.errors == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            eprintln!("mgba-pure: cinema: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Resolves a relative cinema directory that is not relative to the current directory.
///
/// The C runner searches upward from its own location for the `cinema` tree. The same fallback
/// lets `--cinema cinema/...` work whether the binary is launched from the repository root or
/// from `mgba/`; an existing path is always used as given.
fn resolve_base(base: &str) -> PathBuf {
    let path = PathBuf::from(base);
    if path.exists() || path.is_absolute() {
        return path;
    }
    let Ok(executable) = std::env::current_exe() else {
        return path;
    };
    for ancestor in executable.ancestors().skip(1) {
        let candidate = ancestor.join(&path);
        if candidate.exists() {
            return candidate;
        }
    }
    path
}

#[derive(Default)]
struct Summary {
    total: usize,
    passed: usize,
    failed: usize,
    errors: usize,
    xfail: usize,
    xpass: usize,
    skipped: usize,
}

fn run_inner(base: &Path) -> Result<Summary, String> {
    if !base.is_dir() {
        return Err(format!("{} is not a directory", base.display()));
    }
    let tests = collect_tests(base)?;
    if tests.is_empty() {
        return Err(format!("no tests found under {}", base.display()));
    }
    // `CInemaTest` names are relative to the cinema root and the C runner merges every
    // `config.ini` along that name. When the caller points at a subdirectory, recover the
    // conventional `cinema` ancestor so ancestor settings still apply.
    let config_base = cinema_root(base);

    let mut summary = Summary::default();
    for test in &tests {
        let outcome = match run_test(&config_base, test) {
            Ok(outcome) => outcome,
            Err(message) => Outcome::new(Status::Error, Some(message)),
        };
        summary.total += 1;
        match outcome.status {
            Status::Pass => summary.passed += 1,
            Status::Fail => summary.failed += 1,
            Status::Error => summary.errors += 1,
            Status::XFail => summary.xfail += 1,
            Status::XPass => summary.xpass += 1,
            Status::Skip => summary.skipped += 1,
        }
        print_outcome(&test.name, &outcome);
    }
    Ok(summary)
}

fn print_outcome(name: &str, outcome: &Outcome) {
    print!("{name}: {}", outcome.status.label());
    if outcome.failed_frames > 0 {
        print!(
            " (failed frames: {}/{}, failed pixels: {}/{}, distance: {})",
            outcome.failed_frames,
            outcome.total_frames,
            outcome.failed_pixels,
            outcome.total_pixels,
            outcome.distance
        );
    }
    if let Some(note) = &outcome.note {
        print!(" [{note}]");
    }
    println!();
}

fn run_test(base: &Path, test: &Test) -> Result<Outcome, String> {
    let config = load_config(base, &test.directory)?;
    if config.uint("ignore")?.unwrap_or(0) != 0 {
        return Ok(Outcome::new(Status::Skip, Some("ignored".to_owned())));
    }
    let data = std::fs::read(&test.rom)
        .map_err(|error| format!("cannot read {}: {error}", test.rom.display()))?;
    match test.kind {
        TestKind::GameBoy => {
            let mut core = GbCinema::new(data, &config)?;
            run_frames(&mut core, &test.directory, &config)
        }
        TestKind::GameBoyAdvance => {
            let mut core = CinemaMachine::new(data)?;
            run_frames(&mut core, &test.directory, &config)
        }
        TestKind::VideoLog(Platform::Gba) => {
            let mut core = VideoLogCinema::new(&data)?;
            run_frames(&mut core, &test.directory, &config)
        }
        TestKind::VideoLog(Platform::Gb) => {
            // `GBVideoReset` enables the SGB border; `sgb.borders` overrides it.
            let borders = config.core_bool("sgb.borders")?.unwrap_or(true);
            let mut core = GbVideoLogCinema::new(&data, borders)?;
            run_frames(&mut core, &test.directory, &config)
        }
        TestKind::VideoLog(_) => Ok(Outcome::new(
            Status::Skip,
            Some("unsupported video log platform".to_owned()),
        )),
    }
}

/// The nearest ancestor directory named `cinema`, else `base` itself.
fn cinema_root(base: &Path) -> PathBuf {
    for ancestor in base.ancestors() {
        if ancestor.file_name().and_then(|name| name.to_str()) == Some("cinema") {
            return ancestor.to_path_buf();
        }
    }
    base.to_path_buf()
}

/// Merges every `config.ini` from `base` down to `directory`.
fn load_config(base: &Path, directory: &Path) -> Result<Config, String> {
    let mut config = Config::default();
    let relative = directory.strip_prefix(base).unwrap_or(Path::new(""));
    let mut current = base.to_path_buf();
    config.merge_file(&current.join("config.ini"))?;
    for component in relative.components() {
        current.push(component);
        config.merge_file(&current.join("config.ini"))?;
    }
    Ok(config)
}

fn collect_tests(base: &Path) -> Result<Vec<Test>, String> {
    let mut tests = Vec::new();
    walk(base, base, &mut tests)?;
    tests.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(tests)
}

fn walk(base: &Path, directory: &Path, tests: &mut Vec<Test>) -> Result<(), String> {
    let entries = std::fs::read_dir(directory)
        .map_err(|error| format!("cannot read {}: {error}", directory.display()))?;
    let mut entries: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();

    for path in entries {
        if path.is_dir() {
            walk(base, &path, tests)?;
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("test.") {
            continue;
        }
        // `.sym`/`.sav` companions are neither ROMs nor video logs; skip them without reading.
        if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("sym" | "sav" | "png" | "ini")
        ) {
            continue;
        }
        let Some(kind) = classify(&path)? else {
            continue;
        };
        let Some(directory) = path.parent() else {
            continue;
        };
        let Some(name) = test_name(base, directory) else {
            continue;
        };
        tests.push(Test {
            name,
            directory: directory.to_path_buf(),
            rom: path,
            kind,
        });
    }
    Ok(())
}

/// The dot-joined directory path below `base`, matching `CInemaTestInit`.
fn test_name(base: &Path, directory: &Path) -> Option<String> {
    let relative = directory.strip_prefix(base).ok()?;
    let parts: Vec<_> = relative
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect();
    if parts.is_empty() {
        directory
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
    } else {
        Some(parts.join("."))
    }
}

fn classify(path: &Path) -> Result<Option<TestKind>, String> {
    let data = std::fs::read(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if data.starts_with(b"mVL\0") {
        let platform = match data.get(8..12) {
            Some(raw) => Platform::from_raw(
                u32::from_le_bytes(raw.try_into().expect("four bytes")) as i32,
            ),
            None => Platform::None,
        };
        return Ok(Some(TestKind::VideoLog(platform)));
    }
    if crate::gba::is_gba_rom(&data) {
        return Ok(Some(TestKind::GameBoyAdvance));
    }
    if GbCore::is_rom(&mut VecFile::new(data)) {
        return Ok(Some(TestKind::GameBoy));
    }
    Ok(None)
}

/// A decoded baseline PNG.
struct Baseline {
    width: usize,
    height: usize,
    /// Tightly packed 8-bit RGB.
    rgb: Vec<u8>,
}

fn baseline_path(directory: &Path, prefix: &str, frame: u32) -> PathBuf {
    directory.join(format!("{prefix}_{frame:04}.png"))
}

/// Loads and decodes `prefix_NNNN.png`; a missing file yields `None`.
fn load_baseline(directory: &Path, prefix: &str, frame: u32) -> Result<Option<Baseline>, String> {
    let path = baseline_path(directory, prefix, frame);
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot open {}: {error}", path.display())),
    };
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder
        .read_info()
        .map_err(|error| format!("cannot decode {}: {error}", path.display()))?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| format!("cannot decode {}: {error}", path.display()))?;
    let width = info.width as usize;
    let height = info.height as usize;
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Indexed => {
            return Err(format!("{}: indexed PNG is not supported", path.display()));
        }
    };
    if info.bit_depth != png::BitDepth::Eight {
        return Err(format!(
            "{}: unsupported bit depth {:?}",
            path.display(),
            info.bit_depth
        ));
    }
    let data = &buffer[..info.buffer_size()];
    let mut rgb = Vec::with_capacity(width * height * 3);
    match channels {
        3 => rgb.extend_from_slice(data),
        4 => {
            for pixel in data.as_chunks::<4>().0 {
                rgb.extend_from_slice(&pixel[..3]);
            }
        }
        1 => {
            for &gray in data.iter().take(width * height) {
                rgb.extend_from_slice(&[gray, gray, gray]);
            }
        }
        2 => {
            for pixel in data.as_chunks::<2>().0 {
                let gray = pixel[0];
                rgb.extend_from_slice(&[gray, gray, gray]);
            }
        }
        _ => unreachable!(),
    }
    Ok(Some(Baseline {
        width,
        height,
        rgb,
    }))
}

/// Compares `pixels` (`0x00BBGGRR`) against the baseline, returning the number of differing
/// pixels and their summed RGB distance.
fn compare(pixels: &[u32], width: usize, height: usize, baseline: &Baseline) -> (u64, u64) {
    debug_assert_eq!((baseline.width, baseline.height), (width, height));
    let mut failed = 0u64;
    let mut distance = 0u64;
    for y in 0..height {
        let row = &pixels[y * width..(y + 1) * width];
        let expected = &baseline.rgb[y * width * 3..(y + 1) * width * 3];
        for (index, &pixel) in row.iter().enumerate() {
            let offset = index * 3;
            let r = (pixel & 0xFF) as i32;
            let g = ((pixel >> 8) & 0xFF) as i32;
            let b = ((pixel >> 16) & 0xFF) as i32;
            let dr = expected[offset] as i32 - r;
            let dg = expected[offset + 1] as i32 - g;
            let db = expected[offset + 2] as i32 - b;
            if dr != 0 || dg != 0 || db != 0 {
                failed += 1;
                distance += dr.unsigned_abs() as u64
                    + dg.unsigned_abs() as u64
                    + db.unsigned_abs() as u64;
            }
        }
    }
    (failed, distance)
}

/// Parses `frame:mask,...` into the frame→mask schedule. The C runner keeps the first entry for
/// a repeated frame and only changes keys on an exact frame match, which a map reproduces.
fn parse_input(input: &str) -> Result<HashMap<u32, u32>, String> {
    let mut schedule = HashMap::new();
    for entry in input.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (frame, mask) = entry
            .split_once(':')
            .ok_or_else(|| format!("invalid input entry: {entry}"))?;
        let frame: u32 = frame
            .trim()
            .parse()
            .map_err(|_| format!("invalid input frame: {frame}"))?;
        let mask = mask.trim();
        let mask = mask.strip_prefix("0x").unwrap_or(mask);
        let mask = u32::from_str_radix(mask, 16)
            .map_err(|_| format!("invalid input mask: {mask}"))?;
        schedule.entry(frame).or_insert(mask);
    }
    Ok(schedule)
}

/// The C comparison loop: run `skip` frames, then compare `frames` frames against
/// `baseline_NNNN.png`, applying the `fail=1` xbaseline rules.
fn run_frames<C: CinemaCore>(
    core: &mut C,
    directory: &Path,
    config: &Config,
) -> Result<Outcome, String> {
    let skip = config.uint("skip")?.unwrap_or(0);
    let limit = config.uint("frames")?.unwrap_or(3600);
    let fail_mode = config.uint("fail")?.unwrap_or(0) != 0;
    let schedule = match config.testinfo.get("input") {
        Some(input) => parse_input(input)?,
        None => HashMap::new(),
    };

    for _ in 0..skip {
        if !core.run_frame() {
            break;
        }
    }

    let mut status = Status::Pass;
    let mut failed_frames = 0u32;
    let mut total_frames = 0u32;
    let mut failed_pixels = 0u64;
    let mut total_pixels = 0u64;
    let mut distance = 0u64;
    let mut xdiff = false;
    let mut note = None;

    for frame in 0..limit {
        if let Some(&keys) = schedule.get(&frame) {
            core.set_keys(keys);
        }
        let before = core.frame_counter();
        if !core.run_frame() {
            break;
        }
        total_frames += 1;
        if core.frame_counter() <= before {
            status = Status::Fail;
            note.get_or_insert_with(|| format!("frame counter did not advance at frame {frame}"));
            break;
        }

        let (width, height) = core.frame_size();
        let pixels = core.capture()?;

        let mut failed = true;
        let mut baseline_found = false;
        match load_baseline(directory, "baseline", frame)? {
            Some(baseline) => {
                if (baseline.width, baseline.height) == (width, height) {
                    baseline_found = true;
                    let (pixels_failed, pixels_distance) =
                        compare(&pixels, width, height, &baseline);
                    failed = pixels_failed != 0;
                    failed_pixels += pixels_failed;
                    distance += pixels_distance;
                    total_pixels += (width * height) as u64;
                } else {
                    note.get_or_insert_with(|| {
                        format!(
                            "baseline_{frame:04}.png is {}x{}, expected {width}x{height}",
                            baseline.width, baseline.height
                        )
                    });
                }
            }
            None => {
                note.get_or_insert_with(|| format!("missing baseline_{frame:04}.png"));
            }
        }

        if baseline_found && failed {
            failed_frames += 1;
        }
        if failed {
            status = Status::Fail;
            if fail_mode
                && let Some(baseline) = load_baseline(directory, "xbaseline", frame)?
                && (baseline.width, baseline.height) == (width, height)
            {
                let (x_failed, _) = compare(&pixels, width, height, &baseline);
                if x_failed != 0 {
                    if !xdiff {
                        let xnote =
                            format!("xbaseline_{frame:04}.png differs ({x_failed} pixels)");
                        note = Some(match note.take() {
                            Some(previous) => format!("{previous}; {xnote}"),
                            None => xnote,
                        });
                    }
                    xdiff = true;
                }
            }
        }
    }

    if fail_mode {
        if status == Status::Fail && !xdiff {
            status = Status::XFail;
        } else if status == Status::Pass {
            status = Status::XPass;
        }
    }

    Ok(Outcome {
        status,
        failed_frames,
        total_frames,
        failed_pixels,
        total_pixels,
        distance,
        note,
    })
}
