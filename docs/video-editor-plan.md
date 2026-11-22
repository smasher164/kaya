# The video editor — the forcing app for drag and drop, sliders and video (design pass, 2026-09-03)

Status: BUILT 2026-11-22 as Aurora Cut (§9): six screens, each scene shared
verbatim and green on five lanes; the review page is
https://claude.ai/artifact/Bd1SYtDaM2dtiArUvpWnUC. Open: §9's settled choices
and parked items for the maintainer, and docs/deferred.md's two Aurora Cut
entries (the next slice; WinUI's paused cut picture).

The maintainer's ask (2026-09-02): "an app that tests drag and drop,
sliders. a video editor maybe?", then "we should also treat video playback
(and owning the rendering) as requirements for this milestone", where
owning the rendering means docs/canvas-plan.md ruling 16 — the IMAGE
widget's high-rate update path for pixels kaya did not draw, the canvas
plan's one deferred arm. Sliders: "whatever we don't already have". JS:
out of this app and off the phones by ruling (docs/js-plan.md §5); the
app is written in a language that runs natively on all five lanes.

The research behind every claim here: docs/probes/video-playback-2026-09-02.md
(with five companions), docs/probes/dnd-2026-09-02-*.md, and the
drag-and-drop design in docs/dnd-plan.md. Numbers below are theirs.

## §1 What the app is, and what it forces

A TIMELINE EDITOR: a media bin of imported clips, a timeline with tracks,
a clip monitor, a program monitor that cuts between clips at the playhead,
trim handles, a playhead, zoom and volume. Export is out of scope (an
export is a media-engine job, §8).

What each part of it forces out of kaya:

| part of the app | kaya surface it forces |
|---|---|
| dragging a clip along a track, between tracks, from the bin, from Finder/Files | docs/dnd-plan.md's arms on five backends, with drop position, auto-scroll during a drag, and touch on the phones |
| trim handles, playhead, zoom, volume | the slider contract that does not exist yet (§4) |
| the clip monitor and the program monitor | a media player shown by a video view (docs/media-plan.md) |
| the filmstrip and waveform under each clip | offline extraction at import, drawn with the canvas (§5) |
| importing a clip | the file dialogs and picked-file reads that exist |
| the bin and the track list | collections, records and tables that exist |

The app's language: Rust (RULING 1 in §7, RULED 2026-09-29).

## §2 and §3 Video: replaced by docs/media-plan.md (2026-09-29)

These two sections designed the `video` kind as a headless platform
player handing its frames to the image widget's high-rate path, on the
belief that a native player view is a hole kaya cannot draw on. The
research of 2026-09-29 (docs/probes/video-native-2026-09-29/) measured
otherwise: the platform's own view composites with kaya's widgets on
four of five platforms (a bare `AVPlayerLayer` on Apple, a `GtkPicture`
on GTK, `MediaPlayerElement` on WinUI with stated limits; only Android's
SurfaceView is a hole), and it brings captions in the user's style, DRM,
Picture in Picture and HDR for free, all of which the frames route would
have lost. Flutter added an `AVPlayerLayer` platform view to its texture
player in 2025 for the same reasons. The maintainer ruled the new shape
the same day: a media player object, the platform's video view as the
default, a surface widget for composited frames, and a media session.
docs/media-plan.md is the design; the Android and Linux probes of §6
remain its evidence.

## §4 Sliders: the contract that does not exist yet

Today: `slider` carries `value` (F64), `min`, `max`, and one change
occurrence carrying the new value (crates/kaya/src/spec.rs). The editor
needs, and the milestone builds:

- `step`: snap increments, and the keyboard/accessibility increment; a
  frame-stepped playhead is a step of one frame's duration.
- a two-thumb RANGE slider (`low`/`high`) for trim in and out — a new
  kind or a mode of the slider; RULING 6 (a separate `range` kind keeps
  the slider's one-value occurrence intact and is the uniform spelling
  across the four backends, whose native range controls differ most).
- drag-versus-release semantics: a live value while dragging and a
  committed value on release, as two occurrences (`change` live,
  `commit` on release), so a playhead scrubs live and a trim commits once.
- `vertical` orientation (a volume fader).
- touch fidelity on the phones: the thumb's hit slop, the driver's swipe
  verbs already exist for the assertion.

Each of these is a wire change through the spec, all nine bindings'
sugar (check-sugar-surface's census grows the rows), four backends and
the three harness interpreters, on the milestone's usual fan-out.

## §5 Thumbnails and waveforms: offline at import, drawn with the canvas

At import the app extracts a filmstrip (one still per N seconds:
`AVAssetImageGenerator`, media3's `FrameExtractor`, a GStreamer `appsink`
seek + `pull-preroll`, `MediaComposition.GetThumbnailsAsync`) and a peaks
file for the waveform (decode once, min and max per bucket, the
`audiowaveform` .dat shape), and caches both in the app's own directory.
The timeline then draws entirely with existing canvas ops over cached
data — nothing decodes while the user drags.

The one gap on kaya's side: the canvas has no image op, so a filmstrip is
either a row of `image` widgets (works today) or a new `draw_image` op
(a spec change through eight bindings and three interpreter copies).
RULED 2026-09-29 as the `draw_image` op, docs/media-plan.md §8 ruling 3.

Extraction itself is per-platform code in the APP's language, not in
kaya's core — it is an editor feature, not a GUI feature — unless the
maintainer wants `kaya.thumbnail(path, at_ms)` on the asset floor.
Now docs/media-plan.md §8 ruling 4, ruled 2026-09-29 as research first.

## §6 Sequencing: the probes, then depth, then breadth

Two ten-minute probes before any arm is written (the research's D9,
amended for the §3 shape):

1. Android — RUN 2026-09-03 (docs/probes/video-probe-android-2026-09-03.md;
   the probe app is tools/android/videoprobe). An `ExoPlayer` rendering
   a flat-colour clip into a Compose-composited external texture, read
   back through kaya's own window `PixelCopy`: the clip's bytes when a
   frame is up; the SurfaceView control reads the punched hole every
   time. H.264 decoded on every run (`c2.goldfish.h264.decoder`; the VP9
   twin too; no analogue of the HEVC decoder's death), launch to first
   decoded frame 247–450 ms. What the emulator cannot do is PRESENT: under
   `-gpu swiftshader_indirect` about 1.7 frames a second reached the
   window, and by the session's end the pool presented the clip on no
   route at all. So the Android lane asserts geometry, state and timing;
   the flat-colour ink read is a `-gpu host` or physical-device measurement
   before it is a promise (docs/traps.md, "A SurfaceView video reads as a
   transparent hole").
2. Linux — RUN 2026-09-03 (docs/probes/video-probe-linux-2026-09-03.md).
   The lane's container (tools/linux/Dockerfile) installs `libgtk-4-dev`
   and `ffmpeg` and no GStreamer. The set that plays both an H.264/MP4
   and a VP9/WebM clip to EOS under the lane's own Xvfb, through
   `playbin3` -> `gtk4paintablesink` and through `GtkMediaFile`, is
   `gstreamer1.0-plugins-base`, `-good`, `gstreamer1.0-libav`,
   `gstreamer1.0-gtk4` and the two `-dev` packages: 60.3 MB on the 1.9 GB
   image; `-bad`, `-gl` and `-x` are unnecessary and cost 149 MB more.
   The missing-module sentence is "GTK could not find a media module.
   Check your installation." (g-io-error-quark 15), set AT CONSTRUCTION
   before `play()` and byte-identical for no packages and for
   `GTK_MEDIA=none`, so it is a watched branch. Three traps the arm must
   hold (docs/traps.md, "A GStreamer pipeline missing its codec reaches EOS
   with status 0"): a missing CODEC is a bus warning plus a missing-plugin
   message and then a clean EOS; `is_prepared()` is TRUE while the
   missing-module error is set; `GTK_MEDIA=bogus` warns and silently
   plays. And the frame-arrival observable that needs no pixel read: the
   sink's paintable goes 0x0 -> 320x240 on the first frame.

Then the ladder this tree always walks: docs/media-plan.md §7's order for
the player, the video view and the session; then the sliders' contract the same
way; then the fan-out to the four other backends and eight other
bindings; then drag and drop on the timeline (docs/dnd-plan.md's own
sequence); then the app itself, one screen at a time, with its scene
scripts shared verbatim. The matrix before anything is called landed.

## §7 Rulings for the maintainer

1. The app's language: Rust, Go or Python. RULED 2026-09-29 (the
   maintainer): Rust.
2. The `video` kind's surface. RESOLVED 2026-09-29 by docs/media-plan.md
   §0 rulings 2 and 3: a media player object shown by a video view,
   replacing the headless kind.
3. Keep-awake and Now Playing metadata. RESOLVED 2026-09-29 by
   docs/media-plan.md: keep-awake belongs to the player (§2 rule 5), Now
   Playing to the media session (§5).
4. The codec floor. MOVED to docs/media-plan.md §8 ruling 1, RULED
   2026-09-29.
5. What a video scene may assert. MOVED to docs/media-plan.md §8 ruling
   2, RULED 2026-09-29.
6. The range slider: a separate `range` kind (recommended) or a mode of
   `slider`. RULED 2026-09-28 (the maintainer): a separate `range` kind,
   horizontal, two thumbs for trim in and out. The vertical fader is a
   different need, spelled as the `axis` a row, column and scroll take,
   now legal on a slider (recommended, no ruling asked).
7. Filmstrips. MOVED to docs/media-plan.md §8 ruling 3, RULED 2026-09-29.
8. Thumbnail and waveform extraction. MOVED to docs/media-plan.md §8
   ruling 4, ruled 2026-09-29 as research first.
9. The test asset. MOVED to docs/media-plan.md §8 ruling 5, RULED
   2026-09-29.

## §8 What this milestone does not promise, on the record

- A COMPOSED preview beyond cuts: transitions, overlays, an audio mix.
  Every shipped editor takes these from a media engine that is not its UI
  toolkit (Shotcut and Kdenlive from MLT, Pitivi from GES, Olive from
  FFmpeg, Descript and Clipchamp from their own WebCodecs compositors), and
  the four platform composition APIs disagree on frame exactness and seek
  behaviour too much to hide behind one semantics. The program monitor
  cuts between two players at the playhead; that is the editor's
  honest v1.
- Export. A media-engine job, and the same non-promise.
- kaya decoding video, or FFmpeg in the core. Recorded as declined with
  the research's reasons, not deferred.
- JavaScript anywhere in this app, or on the phones (docs/js-plan.md §5).
- (Withdrawn 2026-09-29: the Android video view is a `SurfaceView`,
  with its limits stated in docs/media-plan.md §3; an app that needs the
  video inside kaya's composition uses the surface.)

## §9 The app (written 2026-11-22, before its code)

The app is **Aurora Cut**, the third forcing app, in Rust (ruling 1): one
guest, guests/rust/cut.rs, whose scenes are `cut_bin`, `cut_timeline`,
`cut_drag`, `cut_trim`, `cut_monitor` and `cut_restore`, each its own
tools/scenes/*.steps shared verbatim by the five lanes, built and greened in
that order (§6's "one screen at a time"). The family name follows the
other demo apps' identities (Aurora Notes, Aurora Music). Where a choice
below is not made by §1 to §8 or by the plans they cite, it is marked
"settled by the build, for review".

### §9.1 The screens, and their order

The app is ONE editing screen made of four panels, built and scened in the
order the parts depend on each other:

1. **The media bin.** The project's clips as a list of cards: a still from
   the clip's first frame, its name and its duration in timecode. The two
   sample clips (`media/h264_aac.mp4`, named "Red", and
   `media/h264_frames.mp4`, named "Bands", the test asset of media-plan §8
   ruling 5 and its banded twin) are in a new project's bin; **Import…**
   opens the platform's file dialog and adds the picked clip. Activating a
   card selects it and loads it in the clip monitor.
2. **The clip monitor.** A video view over the selected clip's player, its
   name, **Play** and **Append to Timeline** (Final Cut Pro's Append; the
   one way to add a clip without a drag, so the timeline's scene needs no
   pointer).
3. **The timeline.** One canvas inside a horizontal scroll (§5, media-plan
   §8 ruling 3): a ruler in timecode, the video track V1 drawn as each
   placed clip's filmstrip, the audio track A1 under it drawn as each
   clip's waveform from the reader's peaks, and the playhead. Under the
   canvas: the playhead slider (one frame per step, live while dragged), the
   playhead's timecode, and a zoom slider (points per second). Under that,
   **the sequence list**: one row per placed clip with its name, its
   start, in and out in timecode, selectable, and dragged by its still (the
   bin's cards are dragged by theirs too: a drag handle, settled by the
   build). The selected
   clip is outlined on the canvas and carries **the trim range** (`range`,
   ruling 6), its two thumbs the clip's in and out points, stepped by one
   frame, committing once on release.
4. **The program monitor.** A video view inside a `layers` container
   (docs/layering-plan.md), its overlay the program timecode on the
   overlay fill at the top leading corner, with **Play/Pause**. It cuts
   between two players at the playhead (§8).

Restoration (§9.5) is the sixth scene, over the finished app.

### §9.2 Desktop and phone

On the desktops the window (1180x860) is the familiar editor layout: a top
row holding the bin, the clip monitor and the program monitor side by side
(settled by the build: the clip monitor under the bin pushed the timeline
below the Windows VM's screen); the timeline, its sliders and the sequence list fill the width
below, with no scroll. On the phones (no auxiliary windows) the top row's
axis is vertical and nothing in it grows, and the whole screen sits in one
scroll, so it reads top to bottom as bin, clip monitor, program monitor,
timeline. Settled by the build, for review: the phones keep one screen
rather than taking sections ("Media" and "Edit" in a bar, iMovie's media
browser), because one tree keeps every scene byte-identical on the five
lanes; the cost is that the sequence's rows sit below a phone's window, so
the Android lane drops the one drag that starts there and two selection
reads (tools/lib/lanes/android.py). Sections are the alternative if the
maintainer prefers the phone split. (Built first with `stack_when`, the
growing columns collapsed to nothing inside the phone's scroll on Compose.)

### §9.3 The data model

- **A project**: a bin, a sequence, the playhead and the zoom.
- **A bin clip**: a key, a name, its source (an asset name, or a picked
  file and the durable reference it minted, docs/restoration-plan.md SR11),
  its duration in ms (from a probe player's `duration`), its filmstrip (a
  reader's keyframe-accurate stills every 250 ms at 80x45, each a core-held
  image, media-plan §8 ruling 4) and its peaks (480 samples a pair, 10 ms at
  48 kHz).
- **The sequence**: settled by the build, for review, as ONE MAGNETIC
  STORYLINE (Final Cut Pro's primary storyline, iMovie's timeline): placed
  clips butt end to end in order, so a clip's start is the sum of the
  durations before it, there are no gaps and no overlaps, and a drop's
  point chooses the boundary a clip is inserted at, the nearest one to the
  point. The audio track A1 is the placed clips' own audio, linked to V1.
  A second video track is not offered: a clip over another is composition,
  which §8 does not promise; the program monitor cuts.
- **A placed clip**: a key, its bin clip's key, its in and out points in
  ms within the clip (a frame grid of 40 ms, the assets' 25 fps), so its
  duration is out minus in.
- **The playhead**: ms on the sequence, shown in SMPTE timecode at 25 fps
  through the timecode formatter (`kaya::fmt::timecode`).
- **The zoom**: settled by the build, for review, as the SECONDS ACROSS the
  canvas, 2 to 20, 6 by default, with the playhead fixed at the canvas's
  centre and the sequence moving under it (iMovie's, LumaFusion's and
  CapCut's timeline, Final Cut Pro's scrolling option). The canvas is drawn
  at the size it is given (`on_draw`), so every position on it is a fraction
  of its width and a drop's point maps to a time the same way on five lanes;
  a canvas whose width followed the sequence's length inside a horizontal
  scroll would need a viewbox that changes after creation, which the Rust
  sugar does not offer. The playhead is a slider over the sequence as a
  fraction (the music app's scrubber) beside a timecode number field that
  takes a typed time, frame exact; a slider's bounds have no sugar to change
  after creation (tools/guest-floor.py holds the guests to the sugar).

### §9.4 What each scene asserts

Strings are byte-identical across lanes (invariant 6). What a video view
may be asked is media-plan §8 ruling 2: geometry, state and timing
everywhere, and the picture's colour by `expect_video_ink` where the lanes
read it (every lane since its amendment, Android from the device's own
screencap within its measured tolerance).

- `cut_bin`: the two sample cards' names and durations
  ("00:00:02:00"); each card's still drawn (`expect_ink` on its canvas:
  C83C1E for both first frames); activating "Bands" loads it in the clip
  monitor (`expect_video_ink` C83C1E, the monitor's name label); Import…
  through the platform's dialog (the media_picked scene's verbs) adds
  "picked.mp4" with its duration read from the file.
- `cut_timeline`: Append twice; the sequence list's two rows with their
  starts ("00:00:00:00", "00:00:02:00"); the canvas's drawing
  (`expect_drawing`'s op count and box) and its inks: the filmstrip's grey
  band at "Bands"' 480 ms tile and the waveform; the playhead slider set
  to 2.5 s reads "00:00:02:12"; the zoom slider moves the canvas's width.
- `cut_drag`: a bin card dragged onto the timeline `at 10%` is inserted
  first, and a sequence row dragged `at 90%` moves to the end, read from
  the sequence list's order (`expect_drop_at` reads the point itself); the
  dnd plan's scene verbs, so the legs are EXCLUSIVE where dnd's are.
- `cut_trim`: selecting a row and setting its range thumbs trims it,
  the later clips' starts ripple ("in 00:00:00:10 out 00:00:01:15"), one
  commit per gesture.
- `cut_monitor`: the program monitor at a playhead inside the second clip
  shows that clip at its own time (the overlay's timecode, the active
  player's name, `expect_video_ink`); Play crosses the cut and the program
  label names the other clip; the end pauses at the sequence's length.
- `cut_restore`: after `relaunch resume`, the bin (with an imported clip
  redeemed from its reference), the sequence and its trims, the playhead
  and the zoom are as they were; `relaunch fresh` starts a new project.

### §9.5 Restoration

The project rides the session store (docs/restoration-plan.md, SR17's
consumers as the shape): the bin's entries (an asset name, or the picked
file's reference token), the sequence's keys and points, the playhead and
the zoom, written as the app changes them and read before the first build.
A redeemed reference is a picked handle again, so an imported clip comes
back with no dialog; one that no longer resolves leaves its card marked
missing with the refusal's word (SR12) instead of dropping it. The
selection, the scroll and the monitors' players are not restored beyond
what kaya restores by `a11y_id` on its own. Recent projects are parked
below: they need project files (Save and Open), which the editor does not
have yet.

### §9.6 The look

The demo apps each took their own look (the music app's vivid album
header, the chat app's round pictures, the editor's find bar). Aurora Cut's
is the screening room, built only from kaya's existing styling surface: the
two monitors sit on a dark gradient ground (`ground_gradient` with a near
black), as an editing suite's monitors sit in the dark; the bin's clips
are activatable rounded cards with hover and selection; the program
monitor's timecode is an overlay panel on the picture (`Tint::Overlay`);
the timeline is the canvas's own roles (the series role for clip edges and
the waveform, the down role, kaya's red, for the playhead), so it follows
the appearance. Settled by the build, for review.

### §9.7 What the app does not do, and what is parked

- §8 stands: no composition beyond cuts, no export, no decoding in kaya,
  no JavaScript.
- Settled by the build, for review: no undo in the first slice (kaya's
  undo exists; the editor's edits would each be an undoable transaction,
  the next slice).
- Parked for the maintainer: recent projects by durable reference need a
  project FILE (Save, Save As, Open, Open Recent over `.cutproj` files);
  the session store restores the one open project meanwhile.
- Parked: a drag from Finder or Files straight onto the timeline (dnd's
  file drops exist; the bin's Import is the route in this slice), and
  dragging a clip's edges on the canvas itself (the canvas takes no
  pointer gestures; the trim range is the trim).
- No new kaya surface is needed by §9.1 to §9.6: every call is a ruled,
  built one (canvas and `draw_image`, the reader, the player and video
  view, `layers`, `range`, sliders with `step` and commit, drag and drop
  with a drop's point, the timecode formatter, the session store and
  durable references).
