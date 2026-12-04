package dev.kaya.guests;

import dev.kaya.KayaApp;

/**
 * The sizepolicy scene from the JVM — guests/rust/sizepolicy.rs,
 * tools/scenes/sizepolicy.steps.
 */
public final class SizePolicy {
    /** The declared box of the two CONSTANT-mode canvases: the one number
     * {@code scale} and {@code fixed} disagree about. */
    private static final KayaApp.Viewbox BOX = new KayaApp.Viewbox(300.0, 120.0);

    /** The filled canvases' box: wider than the narrow column, narrower than
     * the window. */
    private static final KayaApp.Viewbox STRIP = new KayaApp.Viewbox(400.0, 40.0);

    /** A rectangle at l..r and t..b as FRACTIONS of the box. */
    private static void panel(KayaApp.Draw d, KayaApp.Viewbox box,
            double l, double t, double r, double b, KayaApp.Paint paint) {
        double w = box.w();
        double h = box.h();
        d.moveTo(l * w, t * h)
            .lineTo(r * w, t * h)
            .lineTo(r * w, b * h)
            .lineTo(l * w, b * h)
            .close()
            .fill(paint, KayaApp.FillRule.NONZERO);
    }

    /** The figure the three drawing canvases share. The centre probe point is
     * opaque, which is what expect_ink rests on. */
    private static void figure(KayaApp.Draw d, KayaApp.Viewbox box) {
        panel(d, box, 0.05, 0.0, 0.95, 1.0, KayaApp.Paint.GROUND);
        panel(d, box, 0.25, 0.0, 0.75, 1.0, KayaApp.Paint.SERIES_FILL);
    }

    /** A series panel boxed in a quarter inset on every side, so a drawing
     * made at another track than the one shown reads wrong on either axis. */
    private static void boxed(KayaApp.Draw d, KayaApp.Viewbox box) {
        panel(d, box, 0.0, 0.0, 1.0, 1.0, KayaApp.Paint.GROUND);
        panel(d, box, 0.25, 0.25, 0.75, 0.75, KayaApp.Paint.SERIES_FILL);
    }

    /** The bar whose RIGHT EDGE is the frame number; the scene asserts exact
     * frames. */
    private static void bar(KayaApp.Draw d, KayaApp.Viewbox box, long frame) {
        panel(d, box, 0.25, 0.0, 0.35 + 0.10 * frame, 1.0, KayaApp.Paint.AXIS);
    }

    /** Seconds back to the frame the harness drove, off the time the guest was
     * HANDED and never a clock of its own (docs/canvas-plan.md §15.4). */
    private static long frameOf(double time) {
        return Math.max(0L, Math.round(time * 60.0));
    }

    public static void app() {
        KayaApp app = new KayaApp();

        app.build(tx -> {
            tx.window(0).title("sizepolicy").size(480.0, 640.0);

            tx.mount(tx.column(col -> {
                // SCALE (the default)
                KayaApp.Widget fit = tx.canvas(BOX).grow(1.0)
                        .a11yId("fit").a11yLabel("Scaled panel");
                tx.draw(fit, d -> figure(d, BOX));

                // FIXED
                KayaApp.Widget mark = tx.canvas(BOX).grow(1.0).fixed()
                        .a11yId("mark").a11yLabel("Fixed mark");
                tx.draw(mark, d -> figure(d, BOX));

                // REDRAW
                tx.canvas(BOX).grow(1.0)
                        .a11yId("live").a11yLabel("Redrawn panel")
                        .onDraw((d, size) -> figure(d, size));

                // TICK: under the harness the clock is the core's own step.
                tx.canvas(BOX).grow(1.0)
                        .a11yId("clock").a11yLabel("Animated bar")
                        .onTick((d, size, time) -> bar(d, size, frameOf(time)));

                // FILL: the track is the column's breadth, wider or narrower
                // than the viewbox.
                KayaApp.Widget span = tx.canvas(STRIP).fill(true)
                        .a11yId("span").a11yLabel("Spanning strip");
                tx.draw(span, d -> figure(d, STRIP));
                tx.column(narrow -> {
                    KayaApp.Widget squeeze = tx.canvas(STRIP).fill(true)
                            .a11yId("squeeze").a11yLabel("Squeezed strip");
                    tx.draw(squeeze, d -> figure(d, STRIP));
                }).maxWidth(200.0).a11yId("narrow");

                // GROWN REDRAW, across a row and down the column.
                tx.row(liverow -> {
                    tx.label("row");
                    tx.canvas(BOX).grow(1.0).a11yId("rowgrow").a11yLabel("Row panel")
                            .onDraw((d, size) -> boxed(d, size));
                }).a11yId("liverow");
                tx.canvas(BOX).grow(1.0).a11yId("colgrow").a11yLabel("Column panel")
                        .onDraw((d, size) -> boxed(d, size));

                // A REDRAW STRIP and a fixed one of the same box, each in a
                // row: squeezed and given its room back, the redraw strip
                // returns to its viewbox.
                tx.row(stripr -> {
                    tx.canvas(STRIP).a11yId("strip").a11yLabel("Redrawn strip")
                            .onDraw((d, size) -> boxed(d, size));
                }).a11yId("stripr");
                tx.row(striprefr -> {
                    KayaApp.Widget stripref = tx.canvas(STRIP).fixed()
                            .a11yId("stripref").a11yLabel("Fixed strip");
                    tx.draw(stripref, d -> boxed(d, STRIP));
                }).a11yId("striprefr");
            }));
            return null;
        });

        app.dispatchLoop();
    }

    private SizePolicy() {}
}
