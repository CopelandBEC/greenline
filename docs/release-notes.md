Greenline 2.3.0-rc.1 — fast PDF markup for drawing, spec and deck review.

This is a release candidate for 2.3.0: feature-complete, and still being tested with Bluebeam Revu. For day-to-day work, 2.2.0 remains the current stable release.

**Install (Windows 10/11, 64-bit):** download `Greenline-2.3.0-rc.1-setup.exe` below and run it. No admin rights needed; it installs for you only. Installing over Redline or an earlier Greenline keeps your markups.
Because the installer isn't code-signed yet, Windows may show "Windows protected your PC": click **More info → Run anyway**.

**New in 2.3: markups you can edit in Bluebeam Revu**

Export a PDF as editable (`Ctrl+Alt+E`), and its markups become standard PDF annotations that Bluebeam Revu and Adobe Acrobat can edit, not just move. Until someone edits them, they look exactly as they did in Greenline.
- **Text boxes and callouts:** change the wording, text size, color and box; drag a callout's tip.
- **Arrows and lines:** move the ends, change the arrowheads.
- **Shapes** (clouds, rectangles, ellipses, highlights, polylines, polygons and freehand pen): reshape, recolor, and change line widths and fills.
- **Measurements:** arrive as Revu measurements and are recalculated as they're edited.
- **Drawing scales come too.** Each sheet or detail scaled in Greenline keeps its scale in Revu and Acrobat, so new measurements made there use the same scale.

**Edits come back to Greenline.** Open the edited PDF in Greenline again, and the changes come back as Greenline markups you can keep working on: new wording and formatting, moved points and tips, colors, line widths and fills. As in 2.2, markups moved, deleted or copied in the other app follow along too.

**Known limitations**
- Hatched fills, line types with symbols, see-through fills and text set to the middle or bottom of a box look as Greenline drew them, but Greenline doesn't yet pass them to Revu in a form Revu keeps: editing such a markup in Revu redraws it plainly. Plain dashed line types carry over.
- A callout with several leaders arrives as a callout plus arrows grouped with it, so they move together.
- Greenline keeps one scale per sheet or detail. A measurement recalibrated on its own in Revu comes back using its sheet's or detail's scale.

Press `F1` in the app for all shortcuts, your name on exported comments, appearance, and the pattern library folder.
