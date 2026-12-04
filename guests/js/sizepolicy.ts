// The canvas size-policy scene (tools/scenes/sizepolicy.steps). ALL FOUR
// CANVASES GROW, or an ungrown track IS its viewbox and nothing differs.

import * as kaya from "kaya-gui";

// The declared box of the two CONSTANT-mode canvases.
const BOX: kaya.Size = [300, 120];

// The filled canvases' box: wider than the narrow column, narrower than the window.
const STRIP: kaya.Size = [400, 40];

/** A rectangle at left..right and top..bottom as FRACTIONS of the box. */
function panel(d: kaya.Draw, box: kaya.Size, left: number, top: number, right: number, bottom: number, paint: kaya.Paint): void {
  const [w, h] = box;
  d.moveTo(left * w, top * h)
    .lineTo(right * w, top * h)
    .lineTo(right * w, bottom * h)
    .lineTo(left * w, bottom * h)
    .close()
    .fill(paint);
}

/** The figure the three drawing canvases share. */
function figure(d: kaya.Draw, box: kaya.Size): void {
  panel(d, box, 0.05, 0.0, 0.95, 1.0, "ground");
  panel(d, box, 0.25, 0.0, 0.75, 1.0, "series_fill");
}

/** A series panel boxed in a quarter inset on every side, so a drawing made
 * at another track than the one shown reads wrong on either axis. */
function boxed(d: kaya.Draw, box: kaya.Size): void {
  panel(d, box, 0.0, 0.0, 1.0, 1.0, "ground");
  panel(d, box, 0.25, 0.25, 0.75, 0.75, "series_fill");
}

/** The bar's RIGHT EDGE is the frame number. */
function bar(d: kaya.Draw, box: kaya.Size, frame: number): void {
  panel(d, box, 0.25, 0.0, 0.35 + 0.1 * frame, 1.0, "axis");
}

/** The guest reads the time it was HANDED, never a clock of its own. */
function frameOf(time: number): number {
  return Math.max(0, Math.round(time * 60.0));
}

const app = new kaya.App();

app.window({ title: "sizepolicy", width: 480, height: 640 }, () => {
  kaya.column(() => {
    // SCALE, the default: declared by writing nothing.
    const fit = kaya.canvas(BOX, { grow: 1 });
    fit.a11yId("fit").a11yLabel("Scaled panel");
    fit.draw((d) => {
      figure(d, BOX);
    });

    // FIXED: drawn at BOX and blitted 1:1.
    const mark = kaya.canvas(BOX, { grow: 1, fixed: true });
    mark.a11yId("mark").a11yLabel("Fixed mark");
    mark.draw((d) => {
      figure(d, BOX);
    });

    // REDRAW: this viewbox is only the size before the first answer.
    const live = kaya.canvas(BOX, { grow: 1, onDraw: figure });
    live.a11yId("live").a11yLabel("Redrawn panel");

    // TICK: once a frame, at the time the platform supplied.
    const clock = kaya.canvas(BOX, { grow: 1, onTick: (d, size, time) => bar(d, size, frameOf(time)) });
    clock.a11yId("clock").a11yLabel("Animated bar");

    // FILL: the track is the column's breadth, wider or narrower than the
    // viewbox.
    const span = kaya.canvas(STRIP).fill(true);
    span.a11yId("span").a11yLabel("Spanning strip");
    span.draw((d) => {
      figure(d, STRIP);
    });
    kaya.column((narrow) => {
      narrow.maxWidth(200).a11yId("narrow");
      const squeeze = kaya.canvas(STRIP).fill(true);
      squeeze.a11yId("squeeze").a11yLabel("Squeezed strip");
      squeeze.draw((d) => {
        figure(d, STRIP);
      });
    });

    // GROWN REDRAW, across a row and down the column.
    kaya.row((liverow) => {
      liverow.a11yId("liverow");
      kaya.label("row");
      kaya.canvas(BOX, { grow: 1, onDraw: boxed }).a11yId("rowgrow").a11yLabel("Row panel");
    });
    kaya.canvas(BOX, { grow: 1, onDraw: boxed }).a11yId("colgrow").a11yLabel("Column panel");

    // A REDRAW STRIP and a fixed one of the same box, each in a row: squeezed
    // and given its room back, the redraw strip returns to its viewbox.
    kaya.row((stripr) => {
      stripr.a11yId("stripr");
      kaya.canvas(STRIP, { onDraw: boxed }).a11yId("strip").a11yLabel("Redrawn strip");
    });
    kaya.row((striprefr) => {
      striprefr.a11yId("striprefr");
      const stripref = kaya.canvas(STRIP, { fixed: true });
      stripref.a11yId("stripref").a11yLabel("Fixed strip");
      stripref.draw((d) => {
        boxed(d, STRIP);
      });
    });
  });
});

app.run();
