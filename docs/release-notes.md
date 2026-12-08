Greenline 2.3.0-rc.1 — fast PDF markup for drawing, spec and deck review. A release candidate: please try it in Bluebeam Revu and report anything off before 2.3.0.

**Install (Windows 10/11, 64-bit):** download `Greenline-2.3.0-rc.1-setup.exe` below and run it. No admin rights needed; it installs for you only. Installing over Redline or an earlier Greenline keeps your markups.
Because the installer isn't code-signed yet, Windows may show "Windows protected your PC": click **More info → Run anyway**.

**New in 2.3**
- **Markups editable in Bluebeam Revu.** In a PDF exported as editable (`Ctrl+Alt+E`), markups are now Revu's own:
  - text boxes and callouts: edit the wording, size, color and box, and drag a callout's tip
  - arrows and lines: drag the ends, change the heads
  - shapes (clouds, rectangles, ellipses, highlights, polylines, polygons, pen): reshape them, recolor them, change widths and fills
  - measurements: Revu measures them again as they're edited

  Until they're edited, each looks exactly as it does in Greenline. Acrobat can edit them too.
- **Scales go along.** Sheets and details with a scale in Greenline get it in Revu and Acrobat too, so anything new measured there uses the same scale.
- **Edits come back.** Open the file in Greenline again after editing it in Revu, and the edits come back as Greenline markups: changed wording and formatting, moved tips and points, new colors, widths and fills. Markups moved, deleted or copied there carry back as in 2.2.
- **What Revu can't hold:** hatches, symbol line types, see-through fills and text set in the middle or at the bottom of a tall box. These show as Greenline drew them until the markup is edited in Revu, then are drawn plainly. A callout with several leaders comes over as one callout plus grouped arrows, since Revu callouts have one leader. A measurement recalibrated on its own in Revu keeps its sheet's or detail's scale when it comes back, as Greenline keeps scales per sheet and detail.

**Please check in Revu** (the sample file has a numbered list of things to try): editing each kind of markup, measuring on a scaled sheet, then saving and opening the file in Greenline again.

Press `F1` in the app for all shortcuts, your name on exported comments, appearance, and the pattern library folder.
