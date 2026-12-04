{-# LANGUAGE OverloadedStrings #-}

-- The sizepolicy scene, Haskell port — guests/rust/sizepolicy.rs,
-- tools/scenes/sizepolicy.steps.

import KayaApp

-- The declared box of the two CONSTANT-mode canvases: the one number `scale`
-- and `fixed` disagree about.
box :: Viewbox
box = Viewbox 300 120

-- The filled canvases' box: wider than the narrow column, narrower than the
-- window.
strip :: Viewbox
strip = Viewbox 400 40

-- A rectangle at l..r and t..b as FRACTIONS of the box.
panel :: Viewbox -> Double -> Double -> Double -> Double -> Paint -> [DrawOp]
panel (Viewbox w h) l t r b paint =
  [ moveTo (l * w) (t * h),
    lineTo (r * w) (t * h),
    lineTo (r * w) (b * h),
    lineTo (l * w) (b * h),
    close,
    fill paint Nonzero
  ]

-- The figure the three drawing canvases share. The centre probe point is
-- opaque, which is what `expect_ink` rests on.
figure :: Viewbox -> [DrawOp]
figure b = panel b 0.05 0 0.95 1 PaintGround ++ panel b 0.25 0 0.75 1 PaintSeriesFill

-- A series panel boxed in a quarter inset on every side, so a drawing made at
-- another track than the one shown reads wrong on either axis.
boxed :: Viewbox -> [DrawOp]
boxed b = panel b 0 0 1 1 PaintGround ++ panel b 0.25 0.25 0.75 0.75 PaintSeriesFill

-- The bar whose RIGHT EDGE is the frame number; the scene pins exact frames.
bar :: Viewbox -> Int -> [DrawOp]
bar b frame = panel b 0.25 0 (0.35 + 0.10 * fromIntegral frame) 1 PaintAxis

-- Seconds back to the frame the harness drove, off the time the guest was
-- HANDED and never a clock of its own (§15.4).
frameOf :: Double -> Int
frameOf time = max 0 (round (time * 60))

main :: IO ()
main = kayaMain $ \app -> do
  (live, clock, rowgrow, colgrow, strip') <- buildTx app $ do
    window primary [WTitle "sizepolicy", WSize 480 640]
    -- SCALE (the default)
    fit <- canvas box (figure box) [Grow 1, A11yId "fit", A11yLabel "Scaled panel"]
    -- FIXED
    mark <- canvas box (figure box) [Grow 1, A11yId "mark", A11yLabel "Fixed mark"]
    fixed mark
    -- REDRAW and TICK declare NO drawing here: the function is the drawing.
    live <- canvas box [] [Grow 1, A11yId "live", A11yLabel "Redrawn panel"]
    clock <- canvas box [] [Grow 1, A11yId "clock", A11yLabel "Animated bar"]
    -- FILL: the track is the column's breadth, wider or narrower than the
    -- viewbox.
    wide <- canvas strip (figure strip) [Fill True, A11yId "span", A11yLabel "Spanning strip"]
    squeeze <- canvas strip (figure strip) [Fill True, A11yId "squeeze", A11yLabel "Squeezed strip"]
    narrow <- column [MaxWidth 200, A11yId "narrow"] [pure squeeze]
    -- GROWN REDRAW, across a row and down the column.
    rowgrow <- canvas box [] [Grow 1, A11yId "rowgrow", A11yLabel "Row panel"]
    liverow <- row [A11yId "liverow"] [labelText "row" [], pure rowgrow]
    colgrow <- canvas box [] [Grow 1, A11yId "colgrow", A11yLabel "Column panel"]
    -- A REDRAW STRIP and a fixed one of the same box, each in a row: squeezed
    -- and given its room back, the redraw strip returns to its viewbox.
    strip' <- canvas strip [] [A11yId "strip", A11yLabel "Redrawn strip"]
    stripr <- row [A11yId "stripr"] [pure strip']
    stripref <- canvas strip (boxed strip) [A11yId "stripref", A11yLabel "Fixed strip"]
    fixed stripref
    striprefr <- row [A11yId "striprefr"] [pure stripref]
    root <-
      column
        [ pure fit, pure mark, pure live, pure clock, pure wide, pure narrow,
          pure liverow, pure colgrow, pure stripr, pure striprefr
        ]
    mount root
    return (live, clock, rowgrow, colgrow, strip')
  onDraw app live figure
  onTick app clock (\size time -> bar size (frameOf time))
  onDraw app rowgrow boxed
  onDraw app colgrow boxed
  onDraw app strip' boxed

