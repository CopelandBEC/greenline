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

**Also new in 2.3: easier to find your way around, and the team's requests**
- **Tool panel** (`Ctrl+Shift+T`, or Panels ⏷ ▸ Tool panel): buttons for the tools and actions you use most, for working by mouse. It's off until you turn it on. Drag it by its grip to any edge of the window, or leave it floating. Right-click the grip to show names or pick its buttons. If you had set up "My toolbar", it stays where it was, along the top.
- **Find a command** (`Ctrl+K`): type a few letters of what you want to do, such as "rotate", "match" or "seal", and press Enter. Each command shows its shortcut, so you learn them as you go.
- **Hints in the status bar** for the tool in hand, such as what Shift does or how to finish a polyline. Right-clicking an empty part of the sheet offers paste, paste in place and select all.
- **Rotate and flip markups**: `Ctrl+R` / `Ctrl+Shift+R` rotate the selected markups 90°, and `Ctrl+Shift+H` / `Ctrl+Shift+J` flip them. These are also under Arrange ⏷ and on the right-click menu, which now has Align too.
- **Match format** (`Q`): select a markup, press Q, then click other markups (or drag a box round them) to give them its look.
- **Dimension, not to scale** (`Shift+D`): a dimension line you type the value into, for sketches and details that aren't drawn to scale.
- **Highlights follow the text**: drag the highlighter from one word to another, and each line between them is highlighted. Hold Alt while dragging for a plain box.
- **New document from a template** (`Ctrl+N` ▸ From a template): start from a copy of one of the PDFs in a templates folder, such as the firm's sketch pads. Set the folder in `F1`.
- **Spell check** while typing notes. Right-click an underlined word for suggestions, or to add it to your dictionary. Building and envelope terms are known already. You can turn spell check off in `F1`.
- **More colors**: the color wheel after the swatches has more named colors, your recent colors and a custom picker. Fills have them too.
- **Break lines** (`Shift+L`): drag across a drawing, then click on the side to cut away. Greenline draws a standard break line and hides the drawing beyond it, out as far as you click. The hidden part is grouped with the line, so moving or deleting the line takes it along, and it stays hidden in exports. In an editable export, the break line is fixed in the page together with what it hides, because moving it in another program would leave the drawing hidden where it was.
- **Fill in PDF forms**: open a PDF with fillable fields and click a field to type into it, tick a box or pick from a list. `Tab` goes on to the next field. What you fill in is saved with your markups (the PDF itself isn't changed), can be undone, and is in the PDF when you export it.
- **Split screen sides you can size**: drag the line between the two sides to give one more room, and double-click it to even them again. Only a click makes a side the active one: scrolling over the other side scrolls it and leaves it inactive, and passing over it on the way to the page thumbnails no longer switches sides.
- **Smaller fixes**: tighter margins around note text; clicking into a note keeps its box size; Shift snaps lines exactly straight or to 45°; `Shift+E` erases and `Shift+S` snapshots; snapshots take in comments made in other programs, such as Bluebeam markups, which used to come out blank; notes in a flattened export of a slide deck no longer spill out of their boxes (the deck's stretched text stretched them too).

**Known limitations**
- Hatched fills, line types with symbols, see-through fills and text set to the middle or bottom of a box look as Greenline drew them, but Greenline doesn't yet pass them to Revu in a form Revu keeps: editing such a markup in Revu redraws it plainly. Plain dashed line types carry over.
- A callout with several leaders arrives as a callout plus arrows grouped with it, so they move together.
- Form fields filled in show on the pages, but not yet in the sidebar's page thumbnails. Signature fields, password fields and buttons that run scripts aren't filled in (a password would otherwise be kept in the markups file and the export).
- Greenline keeps one scale per sheet or detail. A measurement recalibrated on its own in Revu comes back using its sheet's or detail's scale.

Press `F1` in the app for all shortcuts, your name on exported comments, appearance, and the pattern library folder.
