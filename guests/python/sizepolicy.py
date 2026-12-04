"""The canvas size-policy scene (tools/scenes/sizepolicy.steps). ALL FOUR
CANVASES GROW, or an ungrown track IS its viewbox and nothing differs."""

import sys

import kaya

# The declared box of the two CONSTANT-mode canvases.
BOX = (300.0, 120.0)

# The filled canvases' box: wider than the narrow column, narrower than the window.
STRIP = (400.0, 40.0)


def panel(d, box, left, top, right, bottom, paint):
    """An axis-aligned rectangle at left..right and top..bottom as
    FRACTIONS of the box, filled with one paint role."""
    w, h = box
    (d.move_to(left * w, top * h)
     .line_to(right * w, top * h)
     .line_to(right * w, bottom * h)
     .line_to(left * w, bottom * h)
     .close()
     .fill(paint))


def figure(d, box):
    """The figure the three drawing canvases share: a ground panel inset
    a twentieth of the width with a translucent series panel over its
    middle half."""
    panel(d, box, 0.05, 0.0, 0.95, 1.0, "ground")
    panel(d, box, 0.25, 0.0, 0.75, 1.0, "series_fill")


def boxed(d, box):
    """A series panel boxed in a quarter inset on every side, so a drawing
    made at another track than the one shown reads wrong on either axis."""
    panel(d, box, 0.0, 0.0, 1.0, 1.0, "ground")
    panel(d, box, 0.25, 0.25, 0.75, 0.75, "series_fill")


def bar(d, box, frame):
    """The animating canvas's bar, whose RIGHT EDGE is the frame number:
    35 hundredths plus ten per frame."""
    panel(d, box, 0.25, 0.0, 0.35 + 0.10 * frame, 1.0, "axis")


def frame_of(time):
    """Seconds back to the frame the harness drove. The guest reads the
    time it was HANDED and never a clock of its own (§15.4)."""
    return max(0, round(time * 60.0))


app = kaya.App()

with app.window(title="sizepolicy", width=480, height=640):
    with kaya.column():
        # SCALE, the default: declared by writing nothing.
        fit = kaya.canvas(BOX, grow=1)
        fit.a11y_id("fit").a11y_label("Scaled panel")
        with fit.draw() as d:
            figure(d, BOX)

        # FIXED: drawn at BOX and blitted 1:1.
        mark = kaya.canvas(BOX, grow=1, fixed=True)
        mark.a11y_id("mark").a11y_label("Fixed mark")
        with mark.draw() as d:
            figure(d, BOX)

        # REDRAW: this viewbox is only the size before the first answer.
        live = kaya.canvas(BOX, grow=1, on_draw=figure)
        live.a11y_id("live").a11y_label("Redrawn panel")

        # TICK: once a frame, at the time the platform supplied.
        clock = kaya.canvas(
            BOX, grow=1,
            on_tick=lambda d, size, time: bar(d, size, frame_of(time)))
        clock.a11y_id("clock").a11y_label("Animated bar")

        # FILL: the track is the column's breadth, wider or narrower than
        # the viewbox.
        span = kaya.canvas(STRIP).fill(True)
        span.a11y_id("span").a11y_label("Spanning strip")
        with span.draw() as d:
            figure(d, STRIP)
        with kaya.column() as narrow:
            narrow.max_width(200).a11y_id("narrow")
            squeeze = kaya.canvas(STRIP).fill(True)
            squeeze.a11y_id("squeeze").a11y_label("Squeezed strip")
            with squeeze.draw() as d:
                figure(d, STRIP)

        # GROWN REDRAW, across a row and down the column.
        with kaya.row() as liverow:
            liverow.a11y_id("liverow")
            kaya.label("row")
            rowgrow = kaya.canvas(BOX, grow=1, on_draw=boxed)
            rowgrow.a11y_id("rowgrow").a11y_label("Row panel")
        colgrow = kaya.canvas(BOX, grow=1, on_draw=boxed)
        colgrow.a11y_id("colgrow").a11y_label("Column panel")

        # A REDRAW STRIP and a fixed one of the same box, each in a row:
        # squeezed and given its room back, the redraw strip returns to its
        # viewbox.
        with kaya.row() as stripr:
            stripr.a11y_id("stripr")
            strip = kaya.canvas(STRIP, on_draw=boxed)
            strip.a11y_id("strip").a11y_label("Redrawn strip")
        with kaya.row() as striprefr:
            striprefr.a11y_id("striprefr")
            stripref = kaya.canvas(STRIP, fixed=True)
            stripref.a11y_id("stripref").a11y_label("Fixed strip")
            with stripref.draw() as d:
                boxed(d, STRIP)

sys.exit(app.run())
