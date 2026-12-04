(* The sizepolicy scene, OCaml port — guests/rust/sizepolicy.rs,
   tools/scenes/sizepolicy.steps. *)

open Kaya_app

(* The declared box of the two CONSTANT-mode canvases: the one number
   `scale` and `fixed` disagree about. *)
let box : viewbox = (300.0, 120.0)

(* The filled canvases' box: wider than the narrow column, narrower than the
   window. *)
let strip : viewbox = (400.0, 40.0)

(* A rectangle at [l..r] and [t..b] as FRACTIONS of the box. *)
let panel d ((w, h) : viewbox) l t r b paint =
  move_to d (l *. w) (t *. h);
  line_to d (r *. w) (t *. h);
  line_to d (r *. w) (b *. h);
  line_to d (l *. w) (b *. h);
  close d;
  fill d ~paint ()

(* The figure the three drawing canvases share. The centre probe point is
   opaque, which is what [expect_ink] rests on. *)
let figure d box =
  panel d box 0.05 0.0 0.95 1.0 Ground;
  panel d box 0.25 0.0 0.75 1.0 Series_fill

(* A series panel boxed in a quarter inset on every side, so a drawing made at
   another track than the one shown reads wrong on either axis. *)
let boxed d box =
  panel d box 0.0 0.0 1.0 1.0 Ground;
  panel d box 0.25 0.25 0.75 0.75 Series_fill

(* The bar whose RIGHT EDGE is the frame number; the scene pins exact frames. *)
let bar d box frame =
  panel d box 0.25 0.0 (0.35 +. (0.10 *. float_of_int frame)) 1.0 Axis

(* Seconds back to the frame the harness drove, off the time the guest was
   HANDED and never one of its own (§15.4). *)
let frame_of time = int_of_float (Float.max 0.0 (Float.round (time *. 60.0)))

let () =
  let app = Kaya_app.create () in

  build app (fun () ->
     window ~title:"sizepolicy" ~width:480.0 ~height:640.0 ();

     let root =
       column
         [
           (* SCALE (the default) *)
           canvas ~grow:1.0 ~a11y_id:"fit" ~a11y_label:"Scaled panel"
             ~viewbox:box ~draw:(fun d -> figure d box);
           (* FIXED *)
           canvas ~grow:1.0 ~a11y_id:"mark" ~a11y_label:"Fixed mark"
             ~viewbox:box ~draw:(fun d -> figure d box) ~fixed:true;
           (* REDRAW *)
           canvas ~grow:1.0 ~a11y_id:"live" ~a11y_label:"Redrawn panel"
             ~viewbox:box ~on_draw:(fun d size -> figure d size);
           (* TICK: under the harness the clock is the core's own step. *)
           canvas ~grow:1.0 ~a11y_id:"clock" ~a11y_label:"Animated bar"
             ~viewbox:box
             ~on_tick:(fun d size time -> bar d size (frame_of time));
           (* FILL: the track is the column's breadth, wider or narrower than
              the viewbox. *)
           canvas ~fill:true ~a11y_id:"span" ~a11y_label:"Spanning strip"
             ~viewbox:strip ~draw:(fun d -> figure d strip);
           (fun () ->
             let narrow =
               column ~a11y_id:"narrow"
                 [
                   canvas ~fill:true ~a11y_id:"squeeze"
                     ~a11y_label:"Squeezed strip" ~viewbox:strip
                     ~draw:(fun d -> figure d strip);
                 ]
                 ()
             in
             set_max_width narrow 200.0;
             narrow);
           (* GROWN REDRAW, across a row and down the column. *)
           row ~a11y_id:"liverow"
             [
               label ~text:"row";
               canvas ~grow:1.0 ~a11y_id:"rowgrow" ~a11y_label:"Row panel"
                 ~viewbox:box ~on_draw:(fun d size -> boxed d size);
             ];
           canvas ~grow:1.0 ~a11y_id:"colgrow" ~a11y_label:"Column panel"
             ~viewbox:box ~on_draw:(fun d size -> boxed d size);
           (* A REDRAW STRIP and a fixed one of the same box, each in a row:
              squeezed and given its room back, the redraw strip returns to
              its viewbox. *)
           row ~a11y_id:"stripr"
             [
               canvas ~a11y_id:"strip" ~a11y_label:"Redrawn strip"
                 ~viewbox:strip ~on_draw:(fun d size -> boxed d size);
             ];
           row ~a11y_id:"striprefr"
             [
               canvas ~a11y_id:"stripref" ~a11y_label:"Fixed strip"
                 ~viewbox:strip ~draw:(fun d -> boxed d strip) ~fixed:true;
             ];
         ]
         ()
     in
     mount root);

  exit (run app)
