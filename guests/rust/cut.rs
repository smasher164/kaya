//! Aurora Cut, the video editor (docs/video-editor-plan.md §9): a media bin,
//! a clip monitor, a timeline drawn on one canvas, and a program monitor that
//! cuts between two players at the playhead. Its scenes are tools/scenes/cut_*.steps.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use kaya::fmt::{self, TimecodeRate};
use kaya::{
    Accepts, FillRule, FrameAccuracy, ImageId, MediaSource, Op, Paint, Path, PathKey, Place,
    PlayerId, PlayerState, ReadOutcome, Symbol, TextAlign, TextBaseline, Tint, Viewbox,
};

const FRAME_MS: u64 = 40;
const STILL: Viewbox = Viewbox(80.0, 45.0);
const TIMELINE: Viewbox = Viewbox(640.0, 112.0);
const TIMELINE_DESKTOP: Viewbox = Viewbox(640.0, 160.0);
const TIMELINE_PHONE: Viewbox = Viewbox(640.0, 96.0);
const RULER: f64 = 16.0;
const GUTTER: f64 = 22.0;
const VIDEO_TOP: f64 = 18.0;
const VIDEO_H: f64 = 45.0;
const AUDIO_TOP: f64 = 66.0;
const AUDIO_H: f64 = 44.0;
const STRIP_STEP_MS: u64 = 250;
const PEAK_SAMPLES: u32 = 480;
const SAMPLES: [(&str, &str, &str); 2] = [
    ("red", "Red", "media/h264_aac.mp4"),
    ("bands", "Bands", "media/h264_frames.mp4"),
];
const CLIP_DRAG: &str = "clip:";
const PLACED_DRAG: &str = "placed:";

fn rate() -> TimecodeRate {
    TimecodeRate::new(25, 1, false).expect("25 fps is a timecode rate")
}

fn tc(ms: u64) -> String {
    fmt::timecode((ms / FRAME_MS) as i64, rate()).unwrap_or_default()
}

fn snap(ms: f64) -> u64 {
    ((ms.max(0.0) / FRAME_MS as f64).round() as u64) * FRAME_MS
}

#[derive(kaya::KayaGen, Clone, Debug, PartialEq)]
struct BinRow {
    name: String,
    duration: String,
    selected: bool,
    drag: String,
}

#[derive(kaya::KayaGen, Clone, Debug, PartialEq)]
struct SeqRow {
    name: String,
    start: String,
    points: String,
    selected: bool,
    drag: String,
}

#[derive(Clone)]
enum Source {
    Asset(String),
    Picked(kaya::PickedFile, String),
    Missing(String),
}

impl Source {
    fn media(&self) -> Option<MediaSource> {
        match self {
            Source::Asset(name) => Some(MediaSource::asset(name.clone())),
            Source::Picked(file, _) => Some(MediaSource::picked(file)),
            Source::Missing(_) => None,
        }
    }

    fn stored(&self) -> String {
        match self {
            Source::Asset(name) => format!("asset:{name}"),
            Source::Picked(_, token) | Source::Missing(token) => format!("ref:{token}"),
        }
    }
}

struct Clip {
    name: String,
    source: Source,
    duration_ms: u64,
    frames: Vec<(u64, ImageId)>,
    peaks: Vec<(i16, i16)>,
    peak_ms: f64,
}

impl Clip {
    fn frame_at(&self, ms: u64) -> Option<ImageId> {
        self.frames
            .iter()
            .min_by_key(|(at, _)| at.abs_diff(ms))
            .map(|(_, image)| *image)
    }
}

#[derive(Clone)]
struct Placed {
    key: String,
    clip: String,
    in_ms: u64,
    out_ms: u64,
}

impl Placed {
    fn len(&self) -> u64 {
        self.out_ms - self.in_ms
    }
}

#[derive(Default)]
struct Project {
    clips: HashMap<String, Clip>,
    bin_order: Vec<String>,
    seq: Vec<Placed>,
    next: u32,
    playhead: u64,
    span_s: f64,
    selected_bin: Option<String>,
    selected_placed: Option<String>,
    width: std::cell::Cell<f64>,
    trim_ms: u64,
}

impl Project {
    fn total(&self) -> u64 {
        self.seq.iter().map(Placed::len).sum()
    }

    fn starts(&self) -> Vec<u64> {
        let mut at = 0;
        self.seq
            .iter()
            .map(|p| {
                let s = at;
                at += p.len();
                s
            })
            .collect()
    }

    fn at(&self, t: u64) -> Option<(usize, u64)> {
        let starts = self.starts();
        for (i, p) in self.seq.iter().enumerate() {
            if t < starts[i] + p.len() {
                return Some((i, p.in_ms + (t - starts[i])));
            }
        }
        None
    }

    fn fresh_key(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    fn window(&self) -> (f64, f64) {
        let span = self.span_s * 1000.0;
        (self.playhead as f64 - span / 2.0, span)
    }

    fn boundary_near(&self, t: f64) -> usize {
        let mut edges = vec![0u64];
        edges.extend(
            self.starts()
                .iter()
                .zip(&self.seq)
                .map(|(s, p)| s + p.len()),
        );
        edges
            .iter()
            .enumerate()
            .min_by(|a, b| (*a.1 as f64 - t).abs().total_cmp(&(*b.1 as f64 - t).abs()))
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn save(&self, session: &kaya::Session) {
        let bin: Vec<String> = self
            .bin_order
            .iter()
            .filter_map(|k| {
                self.clips
                    .get(k)
                    .map(|c| format!("{k}\t{}\t{}", c.name, c.source.stored()))
            })
            .collect();
        let seq: Vec<String> = self
            .seq
            .iter()
            .map(|p| format!("{}\t{}\t{}\t{}", p.key, p.clip, p.in_ms, p.out_ms))
            .collect();
        session.set_string("bin", &bin.join("\n"));
        session.set_string("seq", &seq.join("\n"));
        session.set_i64("next", i64::from(self.next));
        session.set_i64("playhead", self.playhead as i64);
        session.set_f64("span", self.span_s);
    }
}

/// The timeline: a ruler, V1's filmstrips, A1's waveforms and the playhead
/// at the centre, the sequence moving under it.
fn draw_timeline(d: &mut kaya::Draw, size: Viewbox, p: &Project) {
    let (w, h) = (size.0, size.1);
    p.width.set(w);
    let k = h / TIMELINE.1;
    let (ruler, video_top, video_h) = (RULER * k, VIDEO_TOP * k, VIDEO_H * k);
    let (audio_top, audio_h) = (AUDIO_TOP * k, AUDIO_H * k);
    let (start, span) = p.window();
    let x_of = |t: f64| (t - start) / span * w;
    let rect = |d: &mut kaya::Draw, x0: f64, y0: f64, x1: f64, y1: f64| {
        d.move_to(x0, y0)
            .line_to(x1, y0)
            .line_to(x1, y1)
            .line_to(x0, y1)
            .close();
    };
    rect(d, 0.0, video_top, w, video_top + video_h);
    d.fill(Paint::Ground, FillRule::Nonzero);
    rect(d, 0.0, audio_top, w, audio_top + audio_h);
    d.fill(Paint::Ground, FillRule::Nonzero);
    d.font("", 8.0, 400);
    let first = (start / 1000.0).floor().max(0.0) as u64;
    let last = ((start + span) / 1000.0).ceil().max(0.0) as u64;
    // A timecode label is about 70 points wide: label every second only
    // where seconds are that far apart.
    let every = ((70.0 * span / 1000.0 / w).ceil() as u64).max(1);
    for s in first..=last {
        let x = x_of(s as f64 * 1000.0);
        if x < 0.0 || x > w {
            continue;
        }
        if s % every != 0 {
            d.move_to(x, ruler - 3.0)
                .line_to(x, ruler)
                .stroke(Paint::Axis, 1.0);
            continue;
        }
        d.move_to(x, ruler - 5.0)
            .line_to(x, ruler)
            .stroke(Paint::Axis, 1.0);
        d.text(
            x + 2.0,
            ruler - 6.0,
            &tc(s * 1000),
            Paint::Axis,
            TextAlign::Start,
            TextBaseline::Alphabetic,
        );
    }
    for (placed, at) in p.seq.iter().zip(p.starts()) {
        let Some(clip) = p.clips.get(&placed.clip) else {
            continue;
        };
        let (x0, x1) = (x_of(at as f64), x_of((at + placed.len()) as f64));
        if x1 <= 0.0 || x0 >= w {
            continue;
        }
        let tiles = ((x1 - x0) / (STILL.0 * video_h / STILL.1)).round().max(1.0) as usize;
        let tile_w = (x1 - x0) / tiles as f64;
        for i in 0..tiles {
            let tx0 = x0 + tile_w * i as f64;
            if tx0 + tile_w <= 0.0 || tx0 >= w {
                continue;
            }
            let local =
                placed.in_ms + ((i as f64 + 0.5) / tiles as f64 * placed.len() as f64) as u64;
            if let Some(image) = clip.frame_at(local) {
                d.image(image, tx0, video_top, tile_w, video_h);
            }
        }
        let selected = p.selected_placed.as_deref() == Some(placed.key.as_str());
        let label_x = x0.max(GUTTER) + 2.0;
        let label_w = (clip.name.chars().count() as f64 * 5.0 + 6.0).min((x1 - label_x - 2.0).max(0.0));
        if label_w > 12.0 {
            rect(d, label_x, video_top + 2.0, label_x + label_w, video_top + 14.0);
            d.fill(Paint::Ground, FillRule::Nonzero);
            d.text(
                label_x + 3.0,
                video_top + 11.0,
                &clip.name,
                Paint::Axis,
                TextAlign::Start,
                TextBaseline::Alphabetic,
            );
        }
        rect(d, x0, video_top, x1, video_top + video_h);
        d.stroke(
            if selected { Paint::Series } else { Paint::Axis },
            if selected { 2.0 } else { 1.0 },
        );
        if !clip.peaks.is_empty() {
            let mid = audio_top + audio_h / 2.0;
            let scale = audio_h / 2.0 / 8192.0;
            let cols = ((x1 - x0) / 2.0).ceil().max(1.0) as usize;
            let mut top = Vec::with_capacity(cols + 1);
            let mut bottom = Vec::with_capacity(cols + 1);
            for c in 0..=cols {
                let x = (x0 + 2.0 * c as f64).min(x1);
                let local = placed.in_ms as f64 + (x - x0) / (x1 - x0) * placed.len() as f64;
                let i = ((local / clip.peak_ms) as usize).min(clip.peaks.len() - 1);
                let (lo, hi) = clip.peaks[i];
                top.push((x, mid - f64::from(hi.max(64)) * scale));
                bottom.push((x, mid - f64::from(lo.min(-64)) * scale));
            }
            d.polyline(&top);
            for (x, y) in bottom.iter().rev() {
                d.line_to(*x, *y);
            }
            d.close().fill(Paint::SeriesFill, FillRule::Nonzero);
            rect(d, x0, audio_top, x1, audio_top + audio_h);
            d.stroke(Paint::Axis, 1.0);
        }
    }
    // The track names over the tracks' leading edge, so a point's time is
    // still a fraction of the canvas's width on every lane.
    for (name, top, height) in [("V1", video_top, video_h), ("A1", audio_top, audio_h)] {
        rect(d, 0.0, top, GUTTER, top + height);
        d.fill(Paint::Ground, FillRule::Nonzero);
        d.move_to(GUTTER, top).line_to(GUTTER, top + height).stroke(Paint::Axis, 1.0);
        d.text(
            GUTTER / 2.0,
            top + height / 2.0 + 3.0,
            name,
            Paint::Axis,
            TextAlign::Middle,
            TextBaseline::Alphabetic,
        );
    }
    let x = w / 2.0;
    d.move_to(x - 5.0, 0.0)
        .line_to(x + 5.0, 0.0)
        .line_to(x, 7.0)
        .close()
        .fill(Paint::Down, FillRule::Nonzero);
    d.move_to(x, 0.0).line_to(x, h).stroke(Paint::Down, 2.0);
}

#[derive(Clone)]
enum Msg {
    PickBin(Path),
    PickPlaced(Path),
    Import,
    Imported(Option<kaya::PickedFile>),
    Append,
    ClipPlay,
    ProgramPlay,
    Playhead(f64),
    PlayheadTyped(f64),
    Zoom(f64),
    ZoomBy(f64),
    PrevEdit,
    NextEdit,
    DeleteClip,
    Trim(f64, f64),
    TrimCommit(f64, f64),
    Dropped(kaya::Dropped),
    Probe(PlayerState),
    ProbeFailed(String),
    Frame(String, kaya::Frame),
    Peaks(String, kaya::Peaks),
    ReadDone(String, kaya::ReaderId, ReadOutcome),
    Program(usize, PlayerState),
    ProgramAt(usize, u64),
}

struct Ui {
    bin: kaya::Collection<BinRow>,
    bin_list: kaya::WidgetId,
    seq_list: kaya::WidgetId,
    seq: kaya::Collection<SeqRow>,
    still: kaya::TemplateNodeId,
    placed_still: kaya::TemplateNodeId,
    timeline: kaya::WidgetId,
    playhead_at: kaya::SignalId,
    playhead_frames: kaya::SignalId,
    program_tc: kaya::SignalId,
    program_name: kaya::SignalId,
    zoom: kaya::SignalId,
    zoom_label: kaya::SignalId,
    trim_low: kaya::SignalId,
    trim_high: kaya::SignalId,
    trim_label: kaya::SignalId,
    clip_name: kaya::SignalId,
    status: kaya::SignalId,
    program_video: kaya::WidgetId,
    clip_player: PlayerId,
    probe: PlayerId,
    program: [PlayerId; 2],
    playing: kaya::SignalId,
    stopped: kaya::SignalId,
    can_delete: kaya::SignalId,
}

/// One program player: the placed clip it holds, and the seek to make once
/// it is ready.
#[derive(Default, Clone)]
struct Deck {
    clip: Option<String>,
    ready: bool,
    pending_seek: Option<u64>,
    play_when_ready: bool,
}

pub(crate) fn app(ctx: kaya::AppCtx) {
    let silent = std::env::var_os("KAYA_SELFTEST").is_some();
    let session = kaya::session();
    let project = Rc::new(RefCell::new(Project {
        span_s: 6.0,
        ..Project::default()
    }));
    let msgs = kaya::Messages::<Msg>::new();

    let restored: Vec<(String, String, String)> = session
        .get_string("bin", "")
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            Some((
                f.next()?.to_owned(),
                f.next()?.to_owned(),
                f.next()?.to_owned(),
            ))
        })
        .collect();
    {
        let mut p = project.borrow_mut();
        p.next = session.get_i64("next", 0) as u32;
        p.playhead = session.get_i64("playhead", 0).max(0) as u64;
        p.span_s = session.get_f64("span", 6.0);
        let entries: Vec<(String, String, Source)> = if restored.is_empty() {
            SAMPLES
                .iter()
                .map(|(k, n, a)| {
                    (
                        (*k).to_owned(),
                        (*n).to_owned(),
                        Source::Asset((*a).to_owned()),
                    )
                })
                .collect()
        } else {
            restored
                .into_iter()
                .map(|(k, n, s)| {
                    let source = if let Some(asset) = s.strip_prefix("asset:") {
                        Source::Asset(asset.to_owned())
                    } else {
                        let token = s.strip_prefix("ref:").unwrap_or(&s).to_owned();
                        match kaya::redeem(&token) {
                            Ok(r) => Source::Picked(r.file, r.token),
                            Err(e) => {
                                eprintln!("cut: {n}'s reference did not redeem: {e}");
                                Source::Missing(e.refusal.as_str().to_owned())
                            }
                        }
                    };
                    (k, n, source)
                })
                .collect()
        };
        for (key, name, source) in entries {
            p.bin_order.push(key.clone());
            p.clips.insert(
                key,
                Clip {
                    name,
                    source,
                    duration_ms: 0,
                    frames: Vec::new(),
                    peaks: Vec::new(),
                    peak_ms: 10.0,
                },
            );
        }
        for line in session.get_string("seq", "").lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if let [key, clip, i, o] = f[..] {
                if let (Ok(i), Ok(o)) = (i.parse(), o.parse()) {
                    if p.clips.contains_key(clip) && o > i {
                        p.seq.push(Placed {
                            key: key.to_owned(),
                            clip: clip.to_owned(),
                            in_ms: i,
                            out_ms: o,
                        });
                    }
                }
            }
        }
    }

    let ui = ctx.apply(|tx| build(tx, &msgs, &project, silent));
    msgs.on_drop(ui.timeline, Msg::Dropped);
    msgs.on_player_state(ui.probe, Msg::Probe);
    msgs.on_failed(ui.probe, |why, _| Msg::ProbeFailed(why.name().to_owned()));
    for k in 0..2 {
        msgs.on_player_state(ui.program[k], move |s| Msg::Program(k, s));
        msgs.on_position(ui.program[k], move |ms| Msg::ProgramAt(k, ms));
    }

    let mut editor = Editor {
        ui,
        project,
        session,
        decks: [Deck::default(), Deck::default()],
        active: 0,
        playing: false,
        probing: Vec::new(),
        probe_key: None,
    };
    ctx.apply(|tx| {
        let keys = editor.project.borrow().bin_order.clone();
        for key in keys {
            editor.add_bin_row(tx, &key);
            editor.probing.push(key);
        }
        let placed: Vec<String> = editor
            .project
            .borrow()
            .seq
            .iter()
            .map(|p| p.key.clone())
            .collect();
        for key in placed {
            tx.insert(&editor.ui.seq, key.clone(), editor.seq_row(&key));
        }
        editor.refresh_sequence(tx);
        editor.program_seek(tx);
        editor.probe_next(tx);
    });

    while let Some(msg) = msgs.next(&ctx) {
        match msg {
            Msg::Import => ctx.apply(|tx| {
                let dialog = tx.pick_file().show();
                msgs.on_files(dialog, |files| Msg::Imported(files.into_iter().next()));
            }),
            Msg::Imported(None) => {}
            Msg::Imported(Some(file)) => ctx.apply(|tx| {
                let token = match file.reference() {
                    Ok(token) => token,
                    Err(e) => {
                        eprintln!("cut: {} minted no reference: {e}", file.name);
                        String::new()
                    }
                };
                let key = editor.project.borrow_mut().fresh_key("c");
                {
                    let mut p = editor.project.borrow_mut();
                    p.bin_order.push(key.clone());
                    p.clips.insert(
                        key.clone(),
                        Clip {
                            name: file.name.clone(),
                            source: Source::Picked(file, token),
                            duration_ms: 0,
                            frames: Vec::new(),
                            peaks: Vec::new(),
                            peak_ms: 10.0,
                        },
                    );
                }
                editor.add_bin_row(tx, &key);
                tx.scroll_to_row(editor.ui.bin_list, key.clone());
                editor.probing.push(key);
                editor.save();
                editor.probe_next(tx);
            }),
            Msg::Probe(PlayerState::Ready) => {
                let duration = ctx.player(editor.ui.probe).duration_ms;
                ctx.apply(|tx| editor.probed(tx, &msgs, duration));
            }
            Msg::Probe(_) => {}
            Msg::ProbeFailed(why) => ctx.apply(|tx| {
                if let Some(key) = editor.probe_key.take() {
                    let name = editor
                        .project
                        .borrow()
                        .clips
                        .get(&key)
                        .map(|c| c.name.clone())
                        .unwrap_or_default();
                    tx.write(editor.ui.status, format!("{name} failed {why}"));
                    editor.ui.bin.patch(tx, key).duration(why);
                }
                editor.probe_next(tx);
            }),
            Msg::Frame(key, frame) => ctx.apply(|tx| {
                let placed: Vec<String> = {
                    let mut p = editor.project.borrow_mut();
                    let Some(clip) = p.clips.get_mut(&key) else {
                        return;
                    };
                    clip.frames.push((frame.requested_ms, frame.image));
                    p.seq
                        .iter()
                        .filter(|s| s.clip == key)
                        .map(|s| s.key.clone())
                        .collect()
                };
                if frame.requested_ms == 0 {
                    let path: Path = vec![key.clone().into()];
                    tx.draw_at(editor.ui.still, &path, STILL, |d| {
                        d.image(frame.image, 0.0, 0.0, STILL.0, STILL.1);
                    });
                }
                for placed in placed {
                    editor.draw_placed_still(tx, &placed);
                }
            }),
            Msg::Peaks(key, peaks) => {
                let mut p = editor.project.borrow_mut();
                if let Some(clip) = p.clips.get_mut(&key) {
                    clip.peaks = (0..peaks.len()).map(|i| peaks.pair(i, 0)).collect();
                    clip.peak_ms = f64::from(peaks.samples_per_pair) * 1000.0
                        / f64::from(peaks.sample_rate.max(1));
                }
            }
            Msg::ReadDone(key, reader, outcome) => {
                if let ReadOutcome::Failed(why, _) = &outcome {
                    eprintln!("cut: a read of {key} failed {}", why.name());
                }
                ctx.apply(|tx| {
                    tx.close_reader(reader);
                    editor.redraw(tx);
                });
            }
            Msg::PickBin(path) => {
                let key = path.key::<String>(0);
                ctx.apply(|tx| editor.pick_bin(tx, &key));
            }
            Msg::PickPlaced(path) => {
                let key = path.key::<String>(0);
                ctx.apply(|tx| editor.pick_placed(tx, Some(key)));
            }
            Msg::ClipPlay => ctx.apply(|tx| tx.play(editor.ui.clip_player)),
            Msg::Append => ctx.apply(|tx| {
                let selected = editor.project.borrow().selected_bin.clone();
                if let Some(key) = selected {
                    let at = editor.project.borrow().seq.len();
                    editor.insert_clip(tx, &key, at);
                }
            }),
            Msg::Dropped(d) => ctx.apply(|tx| {
                let kaya::Representation::Text(text) = &d.clip else {
                    return;
                };
                let t = {
                    let p = editor.project.borrow();
                    let (start, span) = p.window();
                    let width = p.width.get().max(1.0);
                    start + d.point.0 / width * span
                };
                let placed = if let Some(key) = text.strip_prefix(CLIP_DRAG) {
                    let at = editor.project.borrow().boundary_near(t);
                    editor.insert_clip(tx, key, at)
                } else if let Some(key) = text.strip_prefix(PLACED_DRAG) {
                    editor.move_placed(tx, key, t);
                    Some(key.to_owned())
                } else {
                    None
                };
                // A dropped clip is shown where it went in the sequence.
                if let Some(key) = placed {
                    tx.scroll_to_row(editor.ui.seq_list, key);
                }
            }),
            Msg::Playhead(v) => ctx.apply(|tx| {
                {
                    let mut p = editor.project.borrow_mut();
                    p.playhead = snap(v * p.total() as f64);
                }
                editor.playhead_moved(tx, false);
                editor.program_seek(tx);
                editor.save();
            }),
            Msg::Zoom(v) => ctx.apply(|tx| editor.zoom_to(tx, v, false)),
            Msg::ZoomBy(by) => ctx.apply(|tx| {
                let span = editor.project.borrow().span_s + by;
                editor.zoom_to(tx, span, true);
            }),
            Msg::PrevEdit => ctx.apply(|tx| editor.jump_edit(tx, false)),
            Msg::NextEdit => ctx.apply(|tx| editor.jump_edit(tx, true)),
            Msg::DeleteClip => ctx.apply(|tx| editor.delete_selected(tx)),
            Msg::Trim(low, high) => ctx.apply(|tx| {
                let span = editor.project.borrow().trim_ms as f64;
                tx.write(
                    editor.ui.trim_label,
                    format!("in {} out {}", tc(snap(low * span)), tc(snap(high * span))),
                );
            }),
            Msg::TrimCommit(low, high) => ctx.apply(|tx| {
                let span = editor.project.borrow().trim_ms as f64;
                editor.trim(tx, snap(low * span), snap(high * span));
            }),
            Msg::PlayheadTyped(frames) => ctx.apply(|tx| {
                {
                    let mut p = editor.project.borrow_mut();
                    p.playhead = ((frames.max(0.0) as u64) * FRAME_MS).min(p.total());
                }
                editor.playhead_moved(tx, true);
                editor.program_seek(tx);
                editor.save();
            }),
            Msg::ProgramPlay => ctx.apply(|tx| editor.program_play(tx)),
            Msg::Program(k, PlayerState::Ready) => ctx.apply(|tx| {
                let deck = &mut editor.decks[k];
                deck.ready = true;
                if let Some(at) = deck.pending_seek.take() {
                    tx.seek(editor.ui.program[k], at);
                }
                if std::mem::take(&mut deck.play_when_ready) {
                    tx.play(editor.ui.program[k]);
                }
            }),
            Msg::Program(k, PlayerState::Ended) => {
                if k == editor.active && editor.playing {
                    ctx.apply(|tx| editor.cut(tx));
                }
            }
            Msg::Program(_, _) => {}
            Msg::ProgramAt(k, ms) => {
                if k == editor.active && editor.playing {
                    ctx.apply(|tx| editor.program_tick(tx, ms));
                }
            }
        }
    }
}

struct Editor {
    ui: Ui,
    project: Rc<RefCell<Project>>,
    session: kaya::Session,
    decks: [Deck; 2],
    active: usize,
    playing: bool,
    probing: Vec<String>,
    probe_key: Option<String>,
}

impl Editor {
    fn save(&self) {
        self.project.borrow().save(&self.session);
    }

    fn bin_row(&self, key: &str) -> BinRow {
        let p = self.project.borrow();
        let clip = &p.clips[key];
        BinRow {
            name: clip.name.clone(),
            duration: match &clip.source {
                Source::Missing(why) => format!("missing ({why})"),
                _ if clip.duration_ms == 0 => "reading".to_owned(),
                _ => tc(clip.duration_ms),
            },
            selected: p.selected_bin.as_deref() == Some(key),
            drag: format!("{CLIP_DRAG}{key}"),
        }
    }

    fn add_bin_row(&self, tx: &mut kaya::Tx<'_>, key: &str) {
        let row = self.bin_row(key);
        tx.insert(&self.ui.bin, key.to_owned(), row);
    }

    fn seq_row(&self, key: &str) -> SeqRow {
        let p = self.project.borrow();
        let starts = p.starts();
        let i = p
            .seq
            .iter()
            .position(|s| s.key == key)
            .expect("a placed clip in the sequence");
        let placed = &p.seq[i];
        SeqRow {
            name: p
                .clips
                .get(&placed.clip)
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            start: tc(starts[i]),
            points: format!("in {} out {}", tc(placed.in_ms), tc(placed.out_ms)),
            selected: p.selected_placed.as_deref() == Some(key),
            drag: format!("{PLACED_DRAG}{key}"),
        }
    }

    /// A placed clip's handle shows its in point's still.
    fn draw_placed_still(&self, tx: &mut kaya::Tx<'_>, key: &str) {
        let image = {
            let p = self.project.borrow();
            p.seq
                .iter()
                .find(|s| s.key == key)
                .and_then(|s| p.clips.get(&s.clip).and_then(|c| c.frame_at(s.in_ms)))
        };
        if let Some(image) = image {
            let path: Path = vec![key.to_owned().into()];
            tx.draw_at(self.ui.placed_still, &path, STILL, |d| {
                d.image(image, 0.0, 0.0, STILL.0, STILL.1);
            });
        }
    }

    fn probe_next(&mut self, tx: &mut kaya::Tx<'_>) {
        if self.probe_key.is_some() {
            return;
        }
        while !self.probing.is_empty() {
            let key = self.probing.remove(0);
            let source = self
                .project
                .borrow()
                .clips
                .get(&key)
                .and_then(|c| c.source.media());
            if let Some(source) = source {
                tx.player_source(self.ui.probe, &source);
                self.probe_key = Some(key);
                return;
            }
        }
        tx.clear_player(self.ui.probe);
    }

    fn probed(&mut self, tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, duration: u64) {
        let Some(key) = self.probe_key.take() else {
            return;
        };
        let source = {
            let mut p = self.project.borrow_mut();
            let Some(clip) = p.clips.get_mut(&key) else {
                return;
            };
            clip.duration_ms = snap(duration as f64);
            clip.source.media()
        };
        let row = self.bin_row(&key);
        tx.update(&self.ui.bin, key.clone(), row);
        if let Some(source) = source {
            let reader = tx.reader(&source);
            let times: Vec<u64> = (0..duration.max(1))
                .step_by(STRIP_STEP_MS as usize)
                .collect();
            let frames = tx.read_frames(reader, &times, (80, 45), FrameAccuracy::Exact);
            let (k1, k2, k3, k4) = (key.clone(), key.clone(), key.clone(), key.clone());
            msgs.on_frame(frames, move |f| Msg::Frame(k1.clone(), f));
            msgs.on_read_done(frames, move |o| Msg::ReadDone(k2.clone(), reader, o));
            let sound = tx.reader(&source);
            let peaks = tx.read_peaks(sound, PEAK_SAMPLES);
            msgs.on_peaks(peaks, move |p| Msg::Peaks(k3.clone(), p.clone()));
            msgs.on_read_done(peaks, move |o| Msg::ReadDone(k4.clone(), sound, o));
        }
        self.probe_next(tx);
    }

    fn redraw(&self, tx: &mut kaya::Tx<'_>) {
        let p = self.project.borrow();
        tx.draw(self.ui.timeline, |d| {
            let size = d.viewbox();
            draw_timeline(d, size, &p);
        });
    }

    fn refresh_sequence(&self, tx: &mut kaya::Tx<'_>) {
        let keys: Vec<String> = self
            .project
            .borrow()
            .seq
            .iter()
            .map(|p| p.key.clone())
            .collect();
        for key in &keys {
            let row = self.seq_row(key);
            tx.update(&self.ui.seq, key.clone(), row);
        }
        let total = self.project.borrow().total();
        {
            let mut p = self.project.borrow_mut();
            p.playhead = p.playhead.min(total);
        }
        self.playhead_moved(tx, true);
    }

    fn pick_bin(&mut self, tx: &mut kaya::Tx<'_>, key: &str) {
        let previous = self
            .project
            .borrow_mut()
            .selected_bin
            .replace(key.to_owned());
        if let Some(previous) = previous {
            if self.project.borrow().clips.contains_key(&previous) {
                self.ui.bin.patch(tx, previous).selected(false);
            }
        }
        self.ui.bin.patch(tx, key.to_owned()).selected(true);
        // The picked card stays in view (a phone's bin scrolls under the
        // monitor).
        tx.scroll_to_row(self.ui.bin_list, key.to_owned());
        let (name, duration, source) = {
            let p = self.project.borrow();
            let clip = &p.clips[key];
            (clip.name.clone(), clip.duration_ms, clip.source.media())
        };
        tx.write(self.ui.clip_name, format!("{name} {}", tc(duration)));
        match source {
            Some(source) => tx.player_source(self.ui.clip_player, &source),
            None => tx.clear_player(self.ui.clip_player),
        }
    }

    fn pick_placed(&mut self, tx: &mut kaya::Tx<'_>, key: Option<String>) {
        let previous =
            std::mem::replace(&mut self.project.borrow_mut().selected_placed, key.clone());
        if let Some(previous) = previous {
            if self.project.borrow().seq.iter().any(|p| p.key == previous) {
                self.ui.seq.patch(tx, previous).selected(false);
            }
        }
        tx.write(self.ui.can_delete, key.is_some());
        let Some(key) = key else {
            tx.write(self.ui.trim_label, "no clip selected");
            self.redraw(tx);
            return;
        };
        self.ui.seq.patch(tx, key.clone()).selected(true);
        tx.scroll_to_row(self.ui.seq_list, key.clone());
        let (duration, in_ms, out_ms) = {
            let p = self.project.borrow();
            let placed = p
                .seq
                .iter()
                .find(|s| s.key == key)
                .expect("a selected placed clip");
            (
                p.clips
                    .get(&placed.clip)
                    .map(|c| c.duration_ms)
                    .unwrap_or(placed.out_ms),
                placed.in_ms,
                placed.out_ms,
            )
        };
        self.project.borrow_mut().trim_ms = duration.max(FRAME_MS);
        tx.write(
            self.ui.trim_low,
            in_ms as f64 / duration.max(FRAME_MS) as f64,
        );
        tx.write(
            self.ui.trim_high,
            out_ms as f64 / duration.max(FRAME_MS) as f64,
        );
        tx.write(
            self.ui.trim_label,
            format!("in {} out {}", tc(in_ms), tc(out_ms)),
        );
        self.redraw(tx);
    }

    fn insert_clip(&mut self, tx: &mut kaya::Tx<'_>, clip: &str, at: usize) -> Option<String> {
        let duration = match self.project.borrow().clips.get(clip) {
            Some(c) if c.duration_ms > 0 => c.duration_ms,
            _ => return None,
        };
        let key = self.project.borrow_mut().fresh_key("p");
        self.project.borrow_mut().seq.insert(
            at,
            Placed {
                key: key.clone(),
                clip: clip.to_owned(),
                in_ms: 0,
                out_ms: duration,
            },
        );
        let row = self.seq_row(&key);
        tx.insert(&self.ui.seq, key.clone(), row);
        self.draw_placed_still(tx, &key);
        self.place_row(tx, &key);
        self.refresh_sequence(tx);
        self.program_seek(tx);
        self.save();
        Some(key)
    }

    fn move_placed(&mut self, tx: &mut kaya::Tx<'_>, key: &str, t: f64) {
        let (old, mut at) = {
            let p = self.project.borrow();
            let Some(old) = p.seq.iter().position(|s| s.key == key) else {
                return;
            };
            (old, p.boundary_near(t))
        };
        if at > old {
            at -= 1;
        }
        if at == old {
            return;
        }
        {
            let mut p = self.project.borrow_mut();
            let placed = p.seq.remove(old);
            p.seq.insert(at, placed);
        }
        self.place_row(tx, key);
        self.refresh_sequence(tx);
        self.program_seek(tx);
        self.save();
    }

    /// Puts a sequence row where the model has it.
    fn place_row(&self, tx: &mut kaya::Tx<'_>, key: &str) {
        let p = self.project.borrow();
        let i = p
            .seq
            .iter()
            .position(|s| s.key == key)
            .expect("a placed clip in the sequence");
        if i + 1 < p.seq.len() {
            tx.move_before(&self.ui.seq, key.to_owned(), p.seq[i + 1].key.clone());
        } else if i > 0 {
            tx.move_after(&self.ui.seq, key.to_owned(), p.seq[i - 1].key.clone());
        }
    }

    fn zoom_to(&self, tx: &mut kaya::Tx<'_>, span: f64, move_slider: bool) {
        let span = span.round().clamp(2.0, 20.0);
        self.project.borrow_mut().span_s = span;
        if move_slider {
            tx.write(self.ui.zoom, span);
        }
        tx.write(self.ui.zoom_label, format!("{span} s"));
        self.redraw(tx);
        self.save();
    }

    /// The playhead to the next or the previous cut point (the sequence's
    /// start, each clip's end).
    fn jump_edit(&mut self, tx: &mut kaya::Tx<'_>, forward: bool) {
        {
            let mut p = self.project.borrow_mut();
            let mut edges = vec![0u64];
            edges.extend(p.starts().iter().zip(&p.seq).map(|(s, c)| s + c.len()));
            let t = p.playhead;
            p.playhead = if forward {
                edges.into_iter().find(|e| *e > t).unwrap_or(t)
            } else {
                edges.into_iter().rev().find(|e| *e < t).unwrap_or(0)
            };
        }
        self.playhead_moved(tx, true);
        self.program_seek(tx);
        self.save();
    }

    fn delete_selected(&mut self, tx: &mut kaya::Tx<'_>) {
        let Some(key) = self.project.borrow_mut().selected_placed.take() else {
            return;
        };
        self.project.borrow_mut().seq.retain(|s| s.key != key);
        tx.remove(&self.ui.seq, key);
        tx.write(self.ui.can_delete, false);
        tx.write(self.ui.trim_label, "no clip selected");
        self.refresh_sequence(tx);
        self.program_seek(tx);
        self.save();
    }

    fn trim(&mut self, tx: &mut kaya::Tx<'_>, low: u64, high: u64) {
        let Some(key) = self.project.borrow().selected_placed.clone() else {
            return;
        };
        {
            let mut p = self.project.borrow_mut();
            let Some(placed) = p.seq.iter_mut().find(|s| s.key == key) else {
                return;
            };
            let high = high.max(low + FRAME_MS);
            placed.in_ms = low;
            placed.out_ms = high;
        }
        let (in_ms, out_ms) = {
            let p = self.project.borrow();
            let placed = p
                .seq
                .iter()
                .find(|s| s.key == key)
                .expect("the trimmed clip");
            (placed.in_ms, placed.out_ms)
        };
        tx.write(
            self.ui.trim_label,
            format!("in {} out {}", tc(in_ms), tc(out_ms)),
        );
        self.refresh_sequence(tx);
        self.program_seek(tx);
        self.save();
    }

    fn playhead_moved(&self, tx: &mut kaya::Tx<'_>, from_player: bool) {
        let t = self.project.borrow().playhead;
        tx.write(self.ui.program_tc, tc(t));
        tx.write(self.ui.playhead_frames, (t / FRAME_MS) as f64);
        if from_player {
            let total = self.project.borrow().total().max(FRAME_MS);
            tx.write(self.ui.playhead_at, t as f64 / total as f64);
        }
        self.redraw(tx);
    }

    fn load(&mut self, tx: &mut kaya::Tx<'_>, k: usize, placed: &Placed, at: u64) {
        let deck = &mut self.decks[k];
        if deck.clip.as_deref() == Some(placed.key.as_str()) {
            if deck.ready {
                tx.seek(self.ui.program[k], at);
            } else {
                deck.pending_seek = Some(at);
            }
            return;
        }
        let source = self
            .project
            .borrow()
            .clips
            .get(&placed.clip)
            .and_then(|c| c.source.media());
        *deck = Deck {
            clip: Some(placed.key.clone()),
            ready: false,
            pending_seek: Some(at),
            play_when_ready: false,
        };
        match source {
            Some(source) => tx.player_source(self.ui.program[k], &source),
            None => tx.clear_player(self.ui.program[k]),
        }
    }

    fn show(&mut self, tx: &mut kaya::Tx<'_>, k: usize) {
        if self.active != k {
            self.active = k;
            tx.show_player(self.ui.program_video, Some(self.ui.program[k]));
        }
    }

    /// The program monitor at the playhead, and the clip after it waiting on
    /// the other player.
    fn program_seek(&mut self, tx: &mut kaya::Tx<'_>) {
        let (found, next) = {
            let p = self.project.borrow();
            let t = if p.playhead >= p.total() {
                p.total().saturating_sub(FRAME_MS)
            } else {
                p.playhead
            };
            match p.at(t) {
                Some((i, local)) => (Some((p.seq[i].clone(), local)), p.seq.get(i + 1).cloned()),
                None => (None, None),
            }
        };
        let Some((placed, local)) = found else {
            tx.write(self.ui.program_name, "program: empty");
            return;
        };
        let other = 1 - self.active;
        if self.decks[self.active].clip.as_deref() != Some(placed.key.as_str())
            && self.decks[other].clip.as_deref() == Some(placed.key.as_str())
        {
            self.show(tx, other);
        }
        let active = self.active;
        self.load(tx, active, &placed, local);
        if let Some(next) = next {
            self.load(tx, 1 - active, &next, next.in_ms);
        }
        let name = self
            .project
            .borrow()
            .clips
            .get(&placed.clip)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        tx.write(
            self.ui.program_name,
            format!("program: {name} at {}", tc(local)),
        );
    }

    fn program_play(&mut self, tx: &mut kaya::Tx<'_>) {
        let k = self.active;
        if self.playing {
            self.playing = false;
            tx.pause(self.ui.program[k]);
            tx.write(self.ui.playing, false);
            tx.write(self.ui.stopped, true);
            return;
        }
        let at_end = {
            let mut p = self.project.borrow_mut();
            if p.total() == 0 {
                return;
            }
            let end = p.playhead + FRAME_MS >= p.total();
            if end {
                p.playhead = 0;
            }
            end
        };
        if at_end {
            self.playhead_moved(tx, true);
            self.program_seek(tx);
        }
        self.playing = true;
        tx.write(self.ui.playing, true);
        tx.write(self.ui.stopped, false);
        let k = self.active;
        if self.decks[k].ready {
            tx.play(self.ui.program[k]);
        } else {
            self.decks[k].play_when_ready = true;
        }
    }

    fn program_tick(&mut self, tx: &mut kaya::Tx<'_>, ms: u64) {
        let k = self.active;
        let (start, placed) = {
            let p = self.project.borrow();
            let Some(key) = self.decks[k].clip.as_deref() else {
                return;
            };
            let Some(i) = p.seq.iter().position(|s| s.key == key) else {
                return;
            };
            (p.starts()[i], p.seq[i].clone())
        };
        if ms + FRAME_MS / 2 >= placed.out_ms {
            self.cut(tx);
            return;
        }
        let local = ms.max(placed.in_ms);
        self.project.borrow_mut().playhead = snap((start + local - placed.in_ms) as f64);
        self.playhead_moved(tx, true);
        let name = self
            .project
            .borrow()
            .clips
            .get(&placed.clip)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        tx.write(
            self.ui.program_name,
            format!("program: {name} at {}", tc(snap(local as f64))),
        );
    }

    /// The cut: the waiting player takes the picture at the next clip's in
    /// point, or the sequence ends.
    fn cut(&mut self, tx: &mut kaya::Tx<'_>) {
        let k = self.active;
        let (end, next) = {
            let p = self.project.borrow();
            let Some(key) = self.decks[k].clip.as_deref() else {
                return;
            };
            let Some(i) = p.seq.iter().position(|s| s.key == key) else {
                return;
            };
            (p.starts()[i] + p.seq[i].len(), p.seq.get(i + 1).cloned())
        };
        tx.pause(self.ui.program[k]);
        self.project.borrow_mut().playhead = end;
        let Some(next) = next else {
            self.playing = false;
            tx.write(self.ui.playing, false);
            tx.write(self.ui.stopped, true);
            self.playhead_moved(tx, true);
            let name = self
                .project
                .borrow()
                .clips
                .get(
                    &self.decks[k]
                        .clip
                        .clone()
                        .and_then(|key| {
                            self.project
                                .borrow()
                                .seq
                                .iter()
                                .find(|s| s.key == key)
                                .map(|s| s.clip.clone())
                        })
                        .unwrap_or_default(),
                )
                .map(|c| c.name.clone())
                .unwrap_or_default();
            tx.write(self.ui.program_name, format!("program: ended after {name}"));
            self.save();
            return;
        };
        let other = 1 - k;
        self.load(tx, other, &next, next.in_ms);
        self.show(tx, other);
        if self.decks[other].ready {
            tx.play(self.ui.program[other]);
        } else {
            self.decks[other].play_when_ready = true;
        }
        let following = {
            let p = self.project.borrow();
            let i = p
                .seq
                .iter()
                .position(|s| s.key == next.key)
                .expect("the next clip");
            p.seq.get(i + 1).cloned()
        };
        if let Some(following) = following {
            self.load(tx, k, &following, following.in_ms);
        }
        self.playhead_moved(tx, true);
        let name = self
            .project
            .borrow()
            .clips
            .get(&next.clip)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        tx.write(
            self.ui.program_name,
            format!("program: {name} at {}", tc(next.in_ms)),
        );
        self.save();
    }
}

const STAGE: kaya::Color = kaya::Color::rgb(0x16, 0x18, 0x1c);

/// The signals and players the panels bind to.
#[derive(Clone, Copy)]
struct Parts {
    playhead_frac: kaya::SignalId,
    playhead_frames: kaya::SignalId,
    trim_low: kaya::SignalId,
    trim_high: kaya::SignalId,
    playing: kaya::SignalId,
    stopped: kaya::SignalId,
    program_tc: kaya::SignalId,
    program_name: kaya::SignalId,
    zoom: kaya::SignalId,
    zoom_label: kaya::SignalId,
    trim_label: kaya::SignalId,
    clip_name: kaya::SignalId,
    status: kaya::SignalId,
    clip_player: PlayerId,
    program: PlayerId,
}

fn button(
    tx: &mut kaya::Tx<'_>,
    msgs: &kaya::Messages<Msg>,
    title: &str,
    symbol: Symbol,
    id: &str,
    msg: Msg,
) -> kaya::WidgetId {
    let b = tx.button(title).symbol(symbol).titled().a11y_id(id).id();
    msgs.on_click(b, msg);
    b
}

fn clip_stage(tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, k: Parts, grow: f64) {
    tx.column(|tx| {
        tx.column(|tx| {
            tx.label(k.clip_name).a11y_id("clip_monitor_name");
            tx.video(k.clip_player)
                .grow(grow)
                .a11y_label("Clip monitor")
                .a11y_id("clip_monitor");
        })
        .grow(grow)
        .fill(true)
        .filled_color(STAGE)
        .inset(12.0)
        .a11y_id("clip_stage");
        tx.row(|tx| {
            button(tx, msgs, "Play", Symbol::Play, "clip_play", Msg::ClipPlay);
            button(tx, msgs, "Append to Timeline", Symbol::Add, "append", Msg::Append);
        });
    })
    .grow(grow)
    .fill(true)
    .a11y_id("clip_panel");
}

fn program_stage(tx: &mut kaya::Tx<'_>, k: Parts, grow: f64) -> kaya::WidgetId {
    let mut video = None;
    tx.column(|tx| {
        tx.layers(|tx| {
            video = Some(
                tx.video(k.program)
                    .a11y_label("Program monitor")
                    .a11y_id("program_monitor")
                    .id(),
            );
            tx.column(|tx| {
                tx.caption(k.program_tc).a11y_id("program_tc");
                tx.caption(k.program_name).max_lines(1).a11y_id("program_name");
            })
            .filled(Tint::Overlay)
            .place(Place::TopLeading)
            .a11y_id("program_overlay");
        })
        .inset(8.0)
        .grow(1.0)
        .a11y_id("program_stack");
    })
    .grow(grow)
    .fill(true)
    .filled_color(STAGE)
    .inset(12.0)
    .a11y_id("program_stage");
    video.expect("the program monitor")
}

fn timecode_field(tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, k: Parts) {
    let field = tx
        .number_field_bound(k.playhead_frames)
        .format(kaya::fmt::NumberFormat::Timecode(rate()))
        .a11y_label("Playhead timecode")
        .a11y_id("playhead_tc")
        .id();
    msgs.on_commit(field, Msg::PlayheadTyped);
}

fn transport(tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, k: Parts) {
    let prev = tx.button("Previous Edit").symbol(Symbol::Previous).a11y_id("prev_edit").id();
    msgs.on_click(prev, Msg::PrevEdit);
    let play = tx
        .button("Play")
        .symbol(Symbol::Play)
        .hidden(k.playing)
        .a11y_id("program_play")
        .id();
    msgs.on_click(play, Msg::ProgramPlay);
    let pause = tx
        .button("Pause")
        .symbol(Symbol::Pause)
        .hidden(k.stopped)
        .a11y_id("program_pause")
        .id();
    msgs.on_click(pause, Msg::ProgramPlay);
    let next = tx.button("Next Edit").symbol(Symbol::Next).a11y_id("next_edit").id();
    msgs.on_click(next, Msg::NextEdit);
}

fn zoom(tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, k: Parts) {
    let caption = tx.signal("Zoom");
    tx.caption(caption);
    let z = tx
        .slider_bound(2.0, 20.0, k.zoom)
        .step(1.0)
        .grow(1.0)
        .max_width(180.0)
        .a11y_label("Zoom")
        .a11y_id("zoom")
        .id();
    msgs.on_value(z, Msg::Zoom);
    tx.caption(k.zoom_label).max_lines(1).a11y_id("zoom_span");
}

/// The scrubber, until the timeline takes a pointer of its own
/// (docs/video-editor-plan.md §9.7).
fn scrubber(tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, k: Parts) {
    let s = tx
        .slider_bound(0.0, 1.0, k.playhead_frac)
        .grow(1.0)
        .a11y_label("Playhead")
        .a11y_id("playhead")
        .id();
    msgs.on_value(s, Msg::Playhead);
}

/// One strip on a desktop; two rows on a phone, the scrubber beside the
/// transport.
fn tools(tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, k: Parts, desktop: bool) {
    if desktop {
        tx.row(|tx| {
            tx.row(|tx| {
                timecode_field(tx, msgs, k);
                transport(tx, msgs, k);
            })
            .grow(1.0)
            .a11y_id("transport");
            tx.row(|tx| zoom(tx, msgs, k)).grow(0.25).a11y_id("zoom_tools");
        })
        .a11y_id("tools");
    } else {
        tx.column(|tx| {
            tx.row(|tx| {
                transport(tx, msgs, k);
                scrubber(tx, msgs, k);
            })
            .a11y_id("transport");
            tx.row(|tx| {
                timecode_field(tx, msgs, k);
                zoom(tx, msgs, k);
            })
            .a11y_id("zoom_tools");
        })
        .fill(true)
        .a11y_id("tools");
    }
}

fn timeline(
    tx: &mut kaya::Tx<'_>,
    msgs: &kaya::Messages<Msg>,
    k: Parts,
    project: &Rc<RefCell<Project>>,
    desktop: bool,
) -> kaya::WidgetId {
    let draw_state = project.clone();
    let id = tx
        .canvas(if desktop { TIMELINE_DESKTOP } else { TIMELINE_PHONE })
        .fill(true)
        .grow(if desktop { 1.0 } else { 0.0 })
        .a11y_id("timeline")
        .a11y_label("Timeline")
        .accepts(&[Accepts::Text])
        .drop_target(&[Op::Copy, Op::Move])
        .on_draw(msgs, move |d, size| {
            draw_timeline(d, size, &draw_state.borrow())
        })
        .id();
    if desktop {
        tx.row(|tx| scrubber(tx, msgs, k)).a11y_id("scrub");
    }
    id
}

fn inspector(tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, k: Parts) {
    tx.row(|tx| {
        let caption = tx.signal("Trim");
        tx.caption(caption);
        let r = tx
            .range_bound(0.0, 1.0, k.trim_low, k.trim_high)
            .grow(1.0)
            .a11y_label("Trim")
            .a11y_id("trim")
            .id();
        msgs.on_range(r, Msg::Trim);
        msgs.on_range_commit(r, Msg::TrimCommit);
        tx.caption(k.trim_label).max_lines(1).a11y_id("trim_points");
    })
    .a11y_id("inspector");
}

/// The bin's cards, then (on a phone) the clip monitor inside the bin's
/// group; a desktop's bin scrolls on its own.
fn media(
    tx: &mut kaya::Tx<'_>,
    msgs: &kaya::Messages<Msg>,
    k: Parts,
    bin: &kaya::Collection<BinRow>,
    desktop: bool,
) -> (kaya::TemplateNodeId, kaya::WidgetId) {
    let mut still = None;
    let mut bin_list = None;
    let mut cards = |tx: &mut kaya::Tx<'_>| {
        tx.column(|tx| {
            let rows = bin.rows(tx);
            let list = rows.id();
            for mut row in rows {
                let (card, still_node) = row.row(|t| {
                    let s = t.canvas(STILL, |_| {});
                    t.column(|t| {
                        let name = t.label(BinRow::name());
                        t.a11y_id(name, "clip_name");
                        let duration = t.caption(BinRow::duration());
                        t.a11y_id(duration, "clip_duration");
                    });
                    s
                });
                row.a11y_id(card, "clip");
                row.a11y_id(still_node, "still");
                row.filled(card, Tint::Neutral);
                row.selected(card, BinRow::selected());
                row.on_activate(card, msgs, Msg::PickBin);
                row.draggable(still_node)
                    .text(BinRow::drag())
                    .allow(Op::Copy)
                    .declare();
                still = Some(still_node);
            }
            tx.a11y_id(list, "bin_rows");
            bin_list = Some(list);
        })
        .fill(true)
        .a11y_id("bin");
    };
    let panel = tx.column(|tx| {
        tx.row(|tx| {
            let heading = tx.signal("Media");
            tx.heading(heading).grow(1.0).a11y_id("media_heading");
            button(tx, msgs, "Import…", Symbol::Add, "import", Msg::Import);
        });
        if desktop {
            tx.scroll(|tx| cards(tx)).grow(1.0).a11y_id("bin_scroll");
        } else {
            cards(tx);
            clip_stage(tx, msgs, k, 0.0);
        }
        tx.label(k.status).a11y_id("status");
    })
    .fill(true)
    .a11y_id("media")
    .id();
    if desktop {
        tx.grow(panel, 0.6);
        tx.max_width(panel, 300.0);
    }
    (
        still.expect("the bin's template declared its still"),
        bin_list.expect("the bin's rows"),
    )
}

/// The sequence: one two-line cell per placed clip, dragged by its still.
fn sequence(
    tx: &mut kaya::Tx<'_>,
    msgs: &kaya::Messages<Msg>,
    seq: &kaya::Collection<SeqRow>,
) -> (kaya::TemplateNodeId, kaya::WidgetId) {
    let mut placed_still = None;
    let rows = seq.rows(tx);
    let list = rows.id();
    for mut row in rows {
        let (item, handle) = row.row(|t| {
            let handle = t.canvas(STILL, |_| {});
            t.column(|t| {
                let name = t.label(SeqRow::name());
                t.max_lines(name, 1);
                t.a11y_id(name, "placed_name");
                t.row(|t| {
                    let start = t.caption(SeqRow::start());
                    t.max_lines(start, 1);
                    t.a11y_id(start, "placed_start");
                    let points = t.caption(SeqRow::points());
                    t.max_lines(points, 1);
                    t.a11y_id(points, "placed_points");
                });
            });
            handle
        });
        // The still is the drag handle: an activatable row starts no
        // drag on Android (docs/traps.md, Aurora Cut's drags).
        row.a11y_id(handle, "placed_still");
        placed_still = Some(handle);
        row.a11y_id(item, "placed");
        row.selected(item, SeqRow::selected());
        row.on_activate(item, msgs, Msg::PickPlaced);
        row.draggable(handle)
            .text(SeqRow::drag())
            .allow(Op::Move)
            .declare();
    }
    tx.a11y_id(list, "sequence");
    (placed_still.expect("the sequence's template declared its still"), list)
}

fn catalog(tx: &mut kaya::Tx<'_>, msgs: &kaya::Messages<Msg>, can_delete: kaya::SignalId) {
    tx.window(kaya::DEFAULT_WINDOW).menu("File", |m| {
        let import = m
            .item("Import…")
            .symbol(Symbol::Add)
            .shortcut("primary+i")
            .primary(true)
            .id();
        msgs.on_menu_item(import, Msg::Import);
    })
    .id();
    tx.window(kaya::DEFAULT_WINDOW).menu("Edit", |m| {
        let delete = m.item("Delete Clip").enabled(can_delete).id();
        msgs.on_menu_item(delete, Msg::DeleteClip);
    })
    .id();
    tx.window(kaya::DEFAULT_WINDOW).menu("Clip", |m| {
        let append = m.item("Append to Timeline").id();
        msgs.on_menu_item(append, Msg::Append);
    })
    .id();
    tx.window(kaya::DEFAULT_WINDOW).menu("Playback", |m| {
        let play = m.item("Play/Pause").id();
        msgs.on_menu_item(play, Msg::ProgramPlay);
    })
    .id();
    tx.window(kaya::DEFAULT_WINDOW).menu("View", |m| {
        let zoom_in = m.item("Zoom In").shortcut("primary+equal").id();
        msgs.on_menu_item(zoom_in, Msg::ZoomBy(-2.0));
        let zoom_out = m.item("Zoom Out").shortcut("primary+minus").id();
        msgs.on_menu_item(zoom_out, Msg::ZoomBy(2.0));
    })
    .id();
}

fn build(
    tx: &mut kaya::Tx<'_>,
    msgs: &kaya::Messages<Msg>,
    project: &Rc<RefCell<Project>>,
    silent: bool,
) -> Ui {
    tx.window(kaya::DEFAULT_WINDOW)
        .title("Aurora Cut")
        .size(1180.0, 860.0);
    let bin = tx.collection::<BinRow>();
    let seq = tx.collection::<SeqRow>();
    let (playhead_at, span) = {
        let p = project.borrow();
        (p.playhead, p.span_s)
    };
    let total = project.borrow().total().max(FRAME_MS);
    let can_delete = tx.signal(false);
    catalog(tx, msgs, can_delete);
    let program = [
        tx.player().muted(silent).id(),
        tx.player().muted(silent).id(),
    ];
    let k = Parts {
        playhead_frac: tx.signal(playhead_at as f64 / total as f64),
        playhead_frames: tx.signal((playhead_at / FRAME_MS) as f64),
        trim_low: tx.signal(0.0),
        trim_high: tx.signal(1.0),
        playing: tx.signal(false),
        stopped: tx.signal(true),
        program_tc: tx.signal(tc(playhead_at)),
        program_name: tx.signal("program: empty"),
        zoom: tx.signal(span),
        zoom_label: tx.signal(format!("{span} s")),
        trim_label: tx.signal("no clip selected"),
        clip_name: tx.signal("no clip"),
        status: tx.signal(""),
        clip_player: tx.player().muted(silent).id(),
        program: program[0],
    };
    let probe = tx.player().muted(true).id();

    // A desktop keeps the editor's three bands; a phone keeps the program
    // monitor, the tools and the timeline on screen and scrolls the rest
    // under them (docs/video-editor-plan.md §9.2).
    let desktop = kaya::capabilities().aux_windows;
    let mut media_parts = None;
    let mut placed_still = None;
    let mut program_video = None;
    let mut timeline_id = None;
    let root = tx
        .column(|tx| {
            if desktop {
                tx.row(|tx| {
                    media_parts = Some(media(tx, msgs, k, &bin, true));
                    clip_stage(tx, msgs, k, 1.0);
                    program_video = Some(program_stage(tx, k, 1.0));
                })
                .grow(1.0)
                .a11y_id("top");
                tools(tx, msgs, k, true);
                timeline_id = Some(timeline(tx, msgs, k, project, true));
                inspector(tx, msgs, k);
                tx.scroll(|tx| {
                    placed_still = Some(sequence(tx, msgs, &seq));
                })
                .grow(0.6)
                .a11y_id("lower_scroll");
            } else {
                program_video = Some(program_stage(tx, k, 0.8));
                tools(tx, msgs, k, false);
                timeline_id = Some(timeline(tx, msgs, k, project, false));
                tx.scroll(|tx| {
                    tx.column(|tx| {
                        inspector(tx, msgs, k);
                        media_parts = Some(media(tx, msgs, k, &bin, false));
                        placed_still = Some(sequence(tx, msgs, &seq));
                    })
                    .a11y_id("lower");
                })
                .grow(1.0)
                .a11y_id("lower_scroll");
            }
        })
        .a11y_id("editor")
        .id();
    tx.mount(root);
    let (still, bin_list) = media_parts.expect("the bin");
    Ui {
        bin,
        seq,
        still,
        bin_list,
        placed_still: placed_still.expect("the sequence").0,
        seq_list: placed_still.expect("the sequence").1,
        timeline: timeline_id.expect("the timeline canvas"),
        playhead_at: k.playhead_frac,
        playhead_frames: k.playhead_frames,
        program_tc: k.program_tc,
        program_name: k.program_name,
        zoom: k.zoom,
        zoom_label: k.zoom_label,
        trim_low: k.trim_low,
        trim_high: k.trim_high,
        trim_label: k.trim_label,
        clip_name: k.clip_name,
        status: k.status,
        program_video: program_video.expect("the program monitor"),
        clip_player: k.clip_player,
        probe,
        program,
        playing: k.playing,
        stopped: k.stopped,
        can_delete,
    }
}

fn main() {
    kaya::run(app)
}
