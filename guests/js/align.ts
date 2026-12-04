// The align conformance scene (tools/scenes/align.steps). The tall image
// has no baseline: its bottom sits ON the text baseline.

import * as kaya from "kaya-gui";

// A 100x20 PNG: exact pixel widths, so row@wrapped breaks onto two lines
// in every lane's window (docs/layout-knobs-plan.md §2).
const WIDE_PNG = new Uint8Array([
  137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68,
  82, 0, 0, 0, 100, 0, 0, 0, 20, 8, 2, 0, 0, 0, 244,
  162, 15, 194, 0, 0, 0, 56, 73, 68, 65, 84, 120, 218, 237, 208,
  1, 13, 0, 0, 8, 3, 160, 7, 177, 164, 109, 141, 99, 133, 7,
  96, 35, 1, 153, 61, 74, 81, 32, 75, 150, 44, 89, 178, 100, 41,
  144, 37, 75, 150, 44, 89, 178, 20, 200, 146, 37, 75, 150, 44, 89,
  10, 122, 15, 34, 121, 229, 167, 65, 55, 75, 87, 0, 0, 0, 0,
  73, 69, 78, 68, 174, 66, 96, 130,
]);

const TALL_PNG = new Uint8Array([
  137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68,
  82, 0, 0, 0, 2, 0, 0, 0, 64, 8, 2, 0, 0, 0, 191,
  68, 49, 20, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 8,
  8, 138, 2, 34, 134, 81, 106, 104, 82, 0, 67, 50, 126, 1, 49,
  1, 65, 124, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
]);

const app = new kaya.App();

app.window({ title: "align" }, () => {
  const probe = kaya.signal("align probe");
  const base = kaya.signal("base\nline");
  const anchor = kaya.signal("anchor");
  const fit = kaya.signal("fit");
  const plain = kaya.signal("plain probe");

  kaya.column({ align: "stretch" }, (root) => {
    root.a11yId("root");
    kaya.column({ align: "center" }, (centered) => {
      centered.a11yId("centered");
      kaya.label({ bind: probe }); // label#0
      kaya.button("mid");
      kaya.row({ align: "baseline" }, (baseline) => {
        baseline.a11yId("baseline");
        // the baseline trio
        kaya.label({ bind: base }); // label#1
        kaya.button("tick");
        kaya.image(TALL_PNG);
      });
    });
    kaya.row(() => {
      // row#1: the stretch pair's host
      kaya.label({ bind: anchor }); // label#2
      kaya.column({ grow: 1, align: "stretch" }, (fitcol) => {
        fitcol.a11yId("fitcol");
        kaya.label({ bind: fit }); // label#3
        kaya.button("wide");
      });
    });
    // row@plain: NO align, so the core's centre default is what the scene
    // reads
    kaya.row((plainRow) => {
      plainRow.a11yId("plain");
      kaya.label({ bind: plain }).a11yId("plainlabel"); // label#4
      kaya.image(TALL_PNG);
    });
    // column@knobs: NO align; fill opts one child out of its default and
    // one in
    kaya.column((knobs) => {
      knobs.a11yId("knobs");
      kaya.textarea().fill(false).a11yId("optout");
      kaya.button("fills").fill(true).a11yId("fills");
      // row@wrapped: six exact-width images flow onto two lines
      kaya.row((wrapped) => {
        wrapped.wrap(true).a11yId("wrapped");
        for (let i = 0; i < 6; i++) kaya.image(WIDE_PNG);
      });
      // column@hug: a column holding a crossing row hugs its widest child,
      // and the row spans it
      kaya.column((hug) => {
        hug.a11yId("hug");
        kaya.row((hugrow) => {
          hugrow.a11yId("hugrow");
          kaya.label("in");
          kaya.button("row");
        });
        kaya.label("the widest child here");
      });
      // row@turned: a row turned vertical starts its children
      kaya.row((turned) => {
        turned.a11yId("turned");
        turned.axis("vertical");
        kaya.label("a");
        kaya.label("a wider label");
      });
    });
  });
});

app.run();
