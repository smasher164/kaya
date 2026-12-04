// ONE ARTIFACT CARRIES EVERY SCENE, named by KAYA_SELFTEST: Android's
// `-buildmode=c-shared` allows one main package (docs/go-mobile-plan.md D3).
package main

import (
	kaya "dev.kaya/bindings/go"

	"dev.kaya/guests/go/a11y"
	"dev.kaya/guests/go/a11yrows"
	"dev.kaya/guests/go/adaptive"
	"dev.kaya/guests/go/align"
	"dev.kaya/guests/go/assets"
	"dev.kaya/guests/go/autofill"
	"dev.kaya/guests/go/background"
	"dev.kaya/guests/go/capture"
	"dev.kaya/guests/go/cards"
	"dev.kaya/guests/go/chat"
	"dev.kaya/guests/go/clipboard"
	"dev.kaya/guests/go/codesurface"
	"dev.kaya/guests/go/colorpicker"
	"dev.kaya/guests/go/commands"
	"dev.kaya/guests/go/confirm"
	"dev.kaya/guests/go/dirty"
	"dev.kaya/guests/go/dnd"
	"dev.kaya/guests/go/dock"
	"dev.kaya/guests/go/doctabs"
	"dev.kaya/guests/go/editor"
	"dev.kaya/guests/go/entry"
	"dev.kaya/guests/go/expander"
	"dev.kaya/guests/go/farend"
	"dev.kaya/guests/go/feed"
	"dev.kaya/guests/go/filedialog"
	"dev.kaya/guests/go/fontpick"
	"dev.kaya/guests/go/format"
	"dev.kaya/guests/go/fullscreen"
	"dev.kaya/guests/go/gallery"
	"dev.kaya/guests/go/grid"
	"dev.kaya/guests/go/grounds"
	"dev.kaya/guests/go/grow"
	"dev.kaya/guests/go/hiderows"
	"dev.kaya/guests/go/identity"
	"dev.kaya/guests/go/layers"
	"dev.kaya/guests/go/layout"
	"dev.kaya/guests/go/media"
	"dev.kaya/guests/go/menus"
	"dev.kaya/guests/go/milestone2"
	"dev.kaya/guests/go/nav"
	"dev.kaya/guests/go/netimage"
	netimagehttp "dev.kaya/guests/go/netimage_http"
	"dev.kaya/guests/go/numberfield"
	"dev.kaya/guests/go/ownundo"
	"dev.kaya/guests/go/panels"
	"dev.kaya/guests/go/panes"
	"dev.kaya/guests/go/pickers"
	"dev.kaya/guests/go/progress"
	"dev.kaya/guests/go/radio"
	rangescene "dev.kaya/guests/go/range"
	"dev.kaya/guests/go/ranges"
	"dev.kaya/guests/go/references"
	"dev.kaya/guests/go/reorder"
	"dev.kaya/guests/go/restore"
	"dev.kaya/guests/go/restoredocs"
	"dev.kaya/guests/go/reveal"
	"dev.kaya/guests/go/richdoc"
	"dev.kaya/guests/go/richlabel"
	"dev.kaya/guests/go/richrows"
	"dev.kaya/guests/go/richtext"
	"dev.kaya/guests/go/rowmenu"
	"dev.kaya/guests/go/safearea"
	"dev.kaya/guests/go/save"
	"dev.kaya/guests/go/scroll"
	"dev.kaya/guests/go/scrollto"
	"dev.kaya/guests/go/search"
	"dev.kaya/guests/go/sections"
	"dev.kaya/guests/go/secure"
	"dev.kaya/guests/go/segmented"
	selectscene "dev.kaya/guests/go/select"
	"dev.kaya/guests/go/shapes"
	"dev.kaya/guests/go/sheet"
	"dev.kaya/guests/go/sizepolicy"
	"dev.kaya/guests/go/sliders"
	"dev.kaya/guests/go/split"
	"dev.kaya/guests/go/stall"
	"dev.kaya/guests/go/styling"
	"dev.kaya/guests/go/submit"
	"dev.kaya/guests/go/table"
	"dev.kaya/guests/go/textarea"
	"dev.kaya/guests/go/timecode"
	"dev.kaya/guests/go/toast"
	"dev.kaya/guests/go/todos"
	"dev.kaya/guests/go/toolbar"
	"dev.kaya/guests/go/tooltips"
	"dev.kaya/guests/go/tracks"
	"dev.kaya/guests/go/typeface"
	"dev.kaya/guests/go/undo"
	"dev.kaya/guests/go/window"
)

// defaultScene is what an EMPTY KAYA_SELFTEST means on a desktop and
// nowhere else; main_android.go refuses an empty name instead.
const defaultScene = "1"

// scenes holds EVERY SCENE THE GO TREE HAS, including ones a host cannot
// run: those die on the capability gate, not in pick().
var scenes = map[string]func() *kaya.App{
	"1":                milestone2.App,
	"a11y":             a11y.App,
	"a11yrows":         a11yrows.App,
	"adaptive":         adaptive.App,
	"align":            align.App,
	"assets":           assets.App,
	"autofill":         autofill.App,
	"background":       background.App,
	"capture":          capture.App,
	"capture_denied":   capture.App,
	"farend":           farend.App,
	"clipboard":        clipboard.App,
	"commands":         commands.App,
	"confirm":          confirm.App,
	"dirty":            dirty.App,
	"doctabs":          doctabs.App,
	"dnd":              dnd.App,
	"editor":           editor.App,
	"editortabs":       editor.App,
	"entry":            entry.App,
	"expander":         expander.App,
	"safearea":         safearea.App,
	"feed":             feed.App,
	"filedialog":       filedialog.App,
	"fullscreen":       fullscreen.App,
	"gallery":          gallery.App,
	"grid":             grid.App,
	"grow":             grow.App,
	"identity":         identity.App,
	"layout":           layout.App,
	"media":            media.App,
	"media_formats":    media.App,
	"media_delivery":   media.App,
	"media_session":    media.App,
	"media_tracks":     media.App,
	"media_feed":       media.App,
	"media_reader":     media.App,
	"listdetail":       split.App,
	"menus":            menus.App,
	"rowmenu":          rowmenu.App,
	"hiderows":         hiderows.App,
	"nav":              nav.App,
	"netimage":         netimage.App,
	"grounds":          grounds.App,
	"layers":           layers.App,
	"layersrtl":        layers.App,
	"shapes":           shapes.App,
	"cards":            cards.App,
	"tracks":           tracks.App,
	"dock":             dock.App,
	"netimage_http":    netimagehttp.App,
	"timecode":         timecode.App,
	"numberfield":      numberfield.App,
	"colorpicker":      colorpicker.App,
	"colorpanel":       colorpicker.App,
	"numberfieldde":    numberfield.App,
	"sheet":            sheet.App,
	"format":           format.App,
	"formatde":         format.App,
	"formatar":         format.App,
	"ownundo":          ownundo.App,
	"panels":           panels.App,
	"panes":            panes.App,
	"pickers":          pickers.App,
	"sliders":          sliders.App,
	"progress":         progress.App,
	"radio":            radio.App,
	"range":            rangescene.App,
	"rangertl":         rangescene.App,
	"ranges":           ranges.App,
	"richdoc":          richdoc.App,
	"richlabel":        richlabel.App,
	"richrows":         richrows.App,
	"richtext":         richtext.App,
	"reorder":          reorder.App,
	"reveal":           reveal.App,
	"codesurface":      codesurface.App,
	"fontpick":         fontpick.App,
	"table":            table.App,
	"save":             save.App,
	"scroll":           scroll.App,
	"references":       references.App,
	"restore":          restore.App,
	"restoredocs":      restoredocs.App,
	"scrollto":         scrollto.App,
	"chat":             chat.App,
	"chatcall":         chat.App,
	"chatrestore":      chat.App,
	"chatkeyboard":     chat.App,
	"editorkeyboard":   editor.App,
	"editorrestore":    editor.App,
	"chatkeyboardland": chat.App,
	"sections":         sections.App,
	"search":           search.App,
	"secure":           secure.App,
	"segmented":        segmented.App,
	"select":           selectscene.App,
	"sizepolicy":       sizepolicy.App,
	"split":            split.App,
	"stall":            stall.App,
	"styling":          styling.App,
	"submit":           submit.App,
	"textarea":         textarea.App,
	"toast":            toast.App,
	"todos":            todos.App,
	"toolbar":          toolbar.App,
	"tooltips":         tooltips.App,
	"typeface":         typeface.App,
	"undo":             undo.App,
	"window":           window.App,
}

// pick is the half both hosts share; the EMPTY name is the arm they answer
// differently.
func pick(scene string) func() *kaya.App {
	build, carried := scenes[scene]
	if !carried {
		panic("kaya: no scene named \"" + scene +
			"\" in this guest; the runner asked for a leg it does not carry")
	}
	return build
}
