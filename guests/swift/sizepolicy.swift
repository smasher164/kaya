// The sizepolicy scene, Swift port — guests/rust/sizepolicy.rs,
// tools/scenes/sizepolicy.steps.

import Foundation
import Kaya

KayaApp.run { app in
    /// The declared box of the two CONSTANT-mode canvases: the one number `scale`
    /// and `fixed` disagree about.
    let box = KayaViewbox(300.0, 120.0)
    // The filled canvases' box: wider than the narrow column, narrower than the window.
    let strip = KayaViewbox(400.0, 40.0)

    /// A rectangle at `l..r` and `t..b` as FRACTIONS of the box.
    func panel(
        _ d: KayaDraw, _ box: KayaViewbox,
        _ l: Double, _ t: Double, _ r: Double, _ b: Double, _ paint: KayaPaint
    ) {
        let (w, h) = (box.w, box.h)
        d.moveTo(l * w, t * h)
            .lineTo(r * w, t * h)
            .lineTo(r * w, b * h)
            .lineTo(l * w, b * h)
            .close()
            .fill(paint, rule: .nonzero)
    }

    /// The figure the three drawing canvases share. The centre probe point is
    /// opaque, which `expect_ink` rests on, and EVERY VERTICAL EDGE IS 0 OR 1:
    /// `expect_drawing` rounds ink bounds to hundredths, so an inset horizontal
    /// edge would round away (the Rust guest derives it).
    func figure(_ d: KayaDraw, _ box: KayaViewbox) {
        panel(d, box, 0.05, 0.0, 0.95, 1.0, .ground)
        panel(d, box, 0.25, 0.0, 0.75, 1.0, .seriesFill)
    }

    /// A series panel boxed in a quarter inset on every side, so a drawing
    /// made at another track than the one shown reads wrong on either axis.
    func boxed(_ d: KayaDraw, _ box: KayaViewbox) {
        panel(d, box, 0.0, 0.0, 1.0, 1.0, .ground)
        panel(d, box, 0.25, 0.25, 0.75, 0.75, .seriesFill)
    }

    /// The bar whose RIGHT EDGE is the frame number; the scene asserts exact
    /// frames.
    func bar(_ d: KayaDraw, _ box: KayaViewbox, _ frame: UInt32) {
        let right = 0.35 + 0.10 * Double(frame)
        panel(d, box, 0.25, 0.0, right, 1.0, .axis)
    }

    /// Seconds back to the frame the harness drove, off the time the guest was
    /// HANDED and never a clock of its own.
    func frameOf(_ time: Double) -> UInt32 {
        UInt32(max((time * 60.0).rounded(), 0.0))
    }

    app.build { tx in
        tx.window(title: "sizepolicy", width: 480, height: 640)
        let root = tx.column { root in
            // SCALE (the default)
            let fit = tx.canvas(box, grow: 1.0)
            tx.setA11yId(fit, "fit")
            tx.setA11yLabel(fit, "Scaled panel")
            tx.draw(fit) { d in figure(d, box) }

            // FIXED
            let mark = tx.canvas(box, grow: 1.0).fixed()
            tx.setA11yId(mark, "mark")
            tx.setA11yLabel(mark, "Fixed mark")
            tx.draw(mark) { d in figure(d, box) }

            // REDRAW
            let live = tx.canvas(box, grow: 1.0)
            tx.setA11yId(live, "live")
            tx.setA11yLabel(live, "Redrawn panel")
            live.onDraw { d, size in figure(d, size) }

            // TICK: under the harness the clock is the core's own step.
            let clock = tx.canvas(box, grow: 1.0)
            tx.setA11yId(clock, "clock")
            tx.setA11yLabel(clock, "Animated bar")
            clock.onTick { d, size, time in bar(d, size, frameOf(time)) }

            // FILL: the track is the column's breadth, wider or narrower than
            // the viewbox.
            let span = tx.canvas(strip)
            tx.setFill(span, true)
            tx.setA11yId(span, "span")
            tx.setA11yLabel(span, "Spanning strip")
            tx.draw(span) { d in figure(d, strip) }
            let narrow = tx.column { narrow in
                let squeeze = tx.canvas(strip)
                tx.setFill(squeeze, true)
                tx.setA11yId(squeeze, "squeeze")
                tx.setA11yLabel(squeeze, "Squeezed strip")
                tx.draw(squeeze) { d in figure(d, strip) }
                return narrow
            }
            tx.setMaxWidth(narrow, 200)
            tx.setA11yId(narrow, "narrow")

            // GROWN REDRAW, across a row and down the column.
            let liverow = tx.row { liverow in
                tx.label("row")
                let rowgrow = tx.canvas(box, grow: 1.0)
                tx.setA11yId(rowgrow, "rowgrow")
                tx.setA11yLabel(rowgrow, "Row panel")
                rowgrow.onDraw { d, size in boxed(d, size) }
                return liverow
            }
            tx.setA11yId(liverow, "liverow")
            let colgrow = tx.canvas(box, grow: 1.0)
            tx.setA11yId(colgrow, "colgrow")
            tx.setA11yLabel(colgrow, "Column panel")
            colgrow.onDraw { d, size in boxed(d, size) }

            // A REDRAW STRIP and a fixed one of the same box, each in a row:
            // squeezed and given its room back, the redraw strip returns to
            // its viewbox.
            let stripr = tx.row { stripr in
                let redrawn = tx.canvas(strip)
                tx.setA11yId(redrawn, "strip")
                tx.setA11yLabel(redrawn, "Redrawn strip")
                redrawn.onDraw { d, size in boxed(d, size) }
                return stripr
            }
            tx.setA11yId(stripr, "stripr")
            let striprefr = tx.row { striprefr in
                let stripref = tx.canvas(strip).fixed()
                tx.setA11yId(stripref, "stripref")
                tx.setA11yLabel(stripref, "Fixed strip")
                tx.draw(stripref) { d in boxed(d, strip) }
                return striprefr
            }
            tx.setA11yId(striprefr, "striprefr")
            return root
        }
        tx.mount(root)
    }
}
