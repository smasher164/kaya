//! The Android packaging: ONE APK hosts every scene, as a cdylib whose one
//! exported symbol is the JNI entry behind dev.kaya.Kaya.nativeStart.
#![allow(dead_code)]

// Empty off Android so `cargo test` still builds every example.
#[cfg(target_os = "android")]
#[path = "milestone2.rs"]
mod milestone2;

#[cfg(target_os = "android")]
#[path = "entry.rs"]
mod entry;

#[cfg(target_os = "android")]
#[path = "gallery.rs"]
mod gallery;

#[cfg(target_os = "android")]
#[path = "todos.rs"]
mod todos;

#[cfg(target_os = "android")]
#[path = "reorder.rs"]
mod reorder;

#[cfg(target_os = "android")]
#[path = "feed.rs"]
mod feed;

#[path = "layout.rs"]
mod layout;

#[path = "align.rs"]
mod align;
#[path = "grow.rs"]
mod grow;
#[path = "confirm.rs"]
mod confirm;
#[path = "stall.rs"]
mod stall;
#[path = "nav.rs"]
mod nav;
mod split;
#[path = "scroll.rs"]
mod scroll;
#[path = "scrollto.rs"]
mod scrollto;
#[path = "fullscreen.rs"]
mod fullscreen;
#[path = "progress.rs"]
mod progress;
#[path = "select.rs"]
mod select;
#[path = "radio.rs"]
mod radio;
#[path = "grid.rs"]
mod grid;
#[path = "textarea.rs"]
mod textarea;
#[path = "sections.rs"]
mod sections;
#[path = "menus.rs"]
mod menus;
#[path = "rowmenu.rs"]
mod rowmenu;
#[path = "hiderows.rs"]
mod hiderows;
#[path = "commands.rs"]
mod commands;
#[path = "a11y.rs"]
mod a11y;
#[path = "a11yrows.rs"]
mod a11yrows;
#[path = "filedialog.rs"]
mod filedialog;
#[path = "clipboard.rs"]
mod clipboard;
#[path = "background.rs"]
mod background;
#[path = "save.rs"]
mod save;
#[path = "saferestore.rs"]
mod saferestore;

#[path = "undo.rs"]
mod undo;

#[path = "dirty.rs"]
mod dirty;

#[path = "ranges.rs"]
mod ranges;

#[path = "richtext.rs"]
mod richtext;

#[path = "ownundo.rs"]
mod ownundo;

#[path = "richlabel.rs"]
mod richlabel;
#[path = "richrows.rs"]
mod richrows;
#[path = "richdoc.rs"]
mod richdoc;

#[path = "notes.rs"]
mod notes;

#[path = "styling.rs"]
mod styling;

#[path = "toolbar.rs"]
mod toolbar;

#[path = "typeface.rs"]
mod typeface;

#[path = "table.rs"]
mod table;

#[path = "windowed.rs"]
mod windowed;

#[path = "identity.rs"]
mod identity;

#[path = "assets.rs"]
mod assets;

#[path = "canvas.rs"]
mod canvas;

#[path = "sizepolicy.rs"]
mod sizepolicy;

#[path = "adaptive.rs"]
mod adaptive;

#[path = "dnd.rs"]
mod dnd;

#[path = "pickers.rs"]
mod pickers;

#[path = "sliders.rs"]
mod sliders;

#[path = "timecode.rs"]
mod timecode;
#[path = "numberfield.rs"]
mod numberfield;

#[path = "colorpicker.rs"]
mod colorpicker;

#[path = "range.rs"]
mod range;
#[path = "media.rs"]
mod media;
#[path = "cut.rs"]
mod cut;
#[path = "capture.rs"]
mod capture;
#[path = "farend.rs"]
mod farend;

#[path = "sheet.rs"]
mod sheet;
#[path = "doctabs.rs"]
mod doctabs;
#[path = "restore.rs"]
mod restore;
#[path = "restoredocs.rs"]
mod restoredocs;
#[path = "references.rs"]
mod references;
#[path = "toast.rs"]
mod toast;
#[path = "format.rs"]
mod format;
mod flexshrink;
mod listrow;
mod stampbefore;
mod mountfocus;
mod tints;
mod icons;
mod layers;
mod layersvideo;

#[path = "submit.rs"]
mod submit;

#[path = "tooltips.rs"]
mod tooltips;

#[path = "search.rs"]
mod search;
#[path = "secure.rs"]
mod secure;
#[path = "autofill.rs"]
mod autofill;
#[path = "reveal.rs"]
mod reveal;
#[path = "codesurface.rs"]
mod codesurface;
#[path = "fontpick.rs"]
mod fontpick;
#[path = "segmented.rs"]
mod segmented;
#[path = "expander.rs"]
mod expander;
#[path = "safearea.rs"]
mod safearea;
#[path = "netimage.rs"]
mod netimage;
#[path = "netimage_http.rs"]
mod netimage_http;
#[path = "grounds.rs"]
mod grounds;
#[path = "shapes.rs"]
mod shapes;
#[path = "cards.rs"]
mod cards;
#[path = "tracks.rs"]
mod tracks;
#[path = "dock.rs"]
mod dock;

#[cfg(target_os = "android")]
#[path = "tasks.rs"]
mod tasks;
mod notify;
mod badge;
mod emoji;

/// A LEG NEEDS ITS ARM HERE — tools/check-stubs.py and the panic below
/// hold that.
#[cfg(target_os = "android")]
fn app(ctx: kaya::AppCtx) {
    match std::env::var("KAYA_SELFTEST").as_deref() {
        Ok("entry") => entry::app(ctx),
        Ok("gallery") => gallery::app(ctx),
        Ok("todos") => todos::app(ctx),
        Ok("reorder") => reorder::app(ctx),
        Ok("feed") => feed::app(ctx),
        Ok("layout") => layout::app(ctx),
        Ok("align") => align::app(ctx),
        Ok("grow") => grow::app(ctx),
        Ok("confirm") => confirm::app(ctx),
        Ok("stall") => stall::app(ctx),
        Ok("nav") => nav::app(ctx),
        Ok("split") => split::app(ctx),
        // Two SCRIPTS, one app: this host cannot perform a resize.
        Ok("listdetail") => split::app(ctx),
        // And its sideways strip under KAYA_LOCALE=ar-EG (tools/scenes/scrollrtl.steps).
        Ok("scroll") | Ok("scrollrtl") => scroll::app(ctx),
        Ok("scrollto") => scrollto::app(ctx),
        Ok("fullscreen") => fullscreen::app(ctx),
        Ok("progress") => progress::app(ctx),
        Ok("select") => select::app(ctx),
        Ok("radio") => radio::app(ctx),
        Ok("grid") => grid::app(ctx),
        Ok("textarea") => textarea::app(ctx),
        Ok("sections") => sections::app(ctx),
        Ok("menus") => menus::app(ctx),
        Ok("rowmenu") => rowmenu::app(ctx),
        Ok("hiderows") => hiderows::app(ctx),
        Ok("commands") => commands::app(ctx),
        Ok("a11y") => a11y::app(ctx),
        Ok("a11yrows") => a11yrows::app(ctx),
        Ok("filedialog") => filedialog::app(ctx),
        Ok("clipboard") => clipboard::app(ctx),
        Ok("background") => background::app(ctx),
        Ok("save") => save::app(ctx),
        Ok("saferestore") => saferestore::app(ctx),
        Ok("undo") => undo::app(ctx),
        Ok("dirty") => dirty::app(ctx),
        Ok("ranges") => ranges::app(ctx),
        Ok("richtext") => richtext::app(ctx),
        Ok("ownundo") => ownundo::app(ctx),
        Ok("richlabel") => richlabel::app(ctx),
        Ok("richrows") => richrows::app(ctx),
        Ok("richdoc") | Ok("richdocax") => richdoc::app(ctx),
        Ok("notes") => notes::app(ctx),
        Ok("styling") => styling::app(ctx),
        Ok("toolbar") => toolbar::app(ctx),
        Ok("table") => table::app(ctx),
        // The COMPILED windowed guest: ledger and varied are Python and
        // stop at the desktops.
        Ok("windowed") => windowed::app(ctx),
        Ok("canvas") => canvas::app(ctx),
        Ok("sizepolicy") => sizepolicy::app(ctx),
        // Narrower than the breakpoint and never resized: first-report arm.
        Ok("adaptive") => adaptive::app(ctx),
        Ok("dnd") => dnd::app(ctx),
        Ok("pickers") => pickers::app(ctx),
        Ok("sliders") => sliders::app(ctx),
        // One guest under two locales, format's shape.
        Ok("timecode") => timecode::app(ctx),
        Ok("numberfield") | Ok("numberfieldde") | Ok("numberfieldar") => numberfield::app(ctx),
        Ok("colorpicker") | Ok("colorpanel") => colorpicker::app(ctx),
        Ok("range") | Ok("rangertl") => range::app(ctx),
        Ok("media_formats") | Ok("media_delivery") | Ok("media_session") | Ok("media_tracks") | Ok("media_feed")
        | Ok("media_picked") | Ok("media_timeout") | Ok("media_reader") => {
            media::app(ctx)
        }
        Ok("capture") | Ok("capture_denied") => capture::app(ctx),
        Ok("cut_bin") | Ok("cut_timeline") | Ok("cut_drag") | Ok("cut_trim")
        | Ok("cut_monitor") | Ok("cut_restore") => cut::app(ctx),
        Ok("farend") => farend::app(ctx),
        Ok("sheet") => sheet::app(ctx),
        Ok("doctabs") => doctabs::app(ctx),
        Ok("restore") => restore::app(ctx),
        Ok("restorefresh") => restore::app(ctx),
        Ok("restoredocs") => restoredocs::app(ctx),
        Ok("references") => references::app(ctx),
        Ok("toast") => toast::app(ctx),
        // One guest under three locales (tools/lib/lanes/android.py's
        // SCENE_LOCALE): a scene selects a SCRIPT, never an app.
        Ok("format") | Ok("formatde") | Ok("formatar") | Ok("formatbig") | Ok("clock24") => format::app(ctx),
        Ok("flexshrink") => flexshrink::app(ctx),
        Ok("listrow") => listrow::app(ctx),
        Ok("stampbefore") => stampbefore::app(ctx),
        Ok("mountfocus") => mountfocus::app(ctx),
        Ok("tints") => tints::app(ctx),
        Ok("icons") => icons::app(ctx),
        // And its right-to-left half under KAYA_LOCALE=ar-EG (tools/scenes/layersrtl.steps).
        Ok("layers") | Ok("layersrtl") => layers::app(ctx),
        Ok("layersvideo") => layersvideo::app(ctx),
        Ok("submit") => submit::app(ctx),
        Ok("tooltips") => tooltips::app(ctx),
        Ok("search") => search::app(ctx),
        Ok("secure") => secure::app(ctx),
        Ok("autofill") => autofill::app(ctx),
        // With the keyboard up (tools/scenes/autofillkeyboard.steps).
        Ok("autofillkeyboard") => autofill::app(ctx),
        Ok("reveal") => reveal::app(ctx),
        Ok("codesurface") | Ok("codesurfacebig") => codesurface::app(ctx),
        Ok("fontpick") => fontpick::app(ctx),
        Ok("segmented") => segmented::app(ctx),
        Ok("expander") => expander::app(ctx),
        Ok("safearea") => safearea::app(ctx),
        Ok("netimage") => netimage::app(ctx),
        Ok("netimage_http") => netimage_http::app(ctx),
        Ok("grounds") => grounds::app(ctx),
        Ok("shapes") => shapes::app(ctx),
        Ok("cards") => cards::app(ctx),
        Ok("tracks") => tracks::app(ctx),
        Ok("dock") => dock::app(ctx),
        Ok("tasks") => tasks::app(ctx),
        Ok("taskspersist") => tasks::app(ctx),
        // The same app under KAYA_LOCALE=ar-EG (tools/scenes/tasksrtl.steps).
        Ok("tasksrtl") => tasks::app(ctx),
        // And at twice the text size (tools/scenes/tasksbig.steps).
        Ok("tasksbig") => tasks::app(ctx),
        // With the keyboard up (tools/scenes/taskskeyboard.steps).
        Ok("taskskeyboard") => tasks::app(ctx),
        // The same app again: an app link opens the screen it names, and
        // the routes are declared on the handlers the tasks app already
        // has (docs/app-links-plan.md L4).
        Ok("links") => tasks::app(ctx),
        Ok("notify") => notify::app(ctx),
        Ok("badge") => badge::app(ctx),
        Ok("emoji") => emoji::app(ctx),
        // WHICH ROUTE THE CORE TAKES IS THE RUNNER'S CHOICE: this leg
        // arrives with a KAYA_ASSET_DIR and resolves through a directory.
        Ok("typeface") => typeface::app(ctx),
        // THE OTHER HALF DOES NOT COME THROUGH THE ASSET ROOT: the launcher
        // icon and android:label are baked by the BUILD.
        Ok("identity") => identity::app(ctx),
        // THE ONE LEG THAT RESOLVES OUT OF ITS OWN PACKAGE: no
        // KAYA_ASSET_DIR, so the core reads through the AssetManager.
        Ok("assets") => assets::app(ctx),
        // "1" is the selftest flag's original spelling.
        Ok("") | Ok("1") | Err(_) => milestone2::app(ctx),
        Ok(other) => panic!("kaya: no scene named \"{other}\" in this guest; the runner asked for a leg it does not carry"),
    }
}

#[cfg(target_os = "android")]
kaya::android_main!(app);
