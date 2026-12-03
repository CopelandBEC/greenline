Greenline 2.1.0-rc.1 — fast PDF markup for drawing, spec and deck review. A release candidate: please try it and report anything off before 2.1.0.

**Install (Windows 10/11, 64-bit):** download `Greenline-2.1.0-rc.1-setup.exe` below and run it. No admin rights needed; it installs for you only. Installing over Redline or an earlier Greenline keeps your markups.
Because the installer isn't code-signed yet, Windows may show "Windows protected your PC": click **More info → Run anyway**.

**New in 2.1**
- **Note boxes take a height.** Drag a note's or callout's bottom edge or corner (or draw the box with `T`); it keeps that size. **Fit text to box** (the ⏷ beside the text size) sizes the text to the biggest that fits it.
- **Text alignment.** Left, center or right, and top, middle or bottom, from the menu beside **B I U**.
- **Text sizes from 4 to 72 pt.** Type or drag any size in the toolbar; presets in its ⏷ menu.
- **Arrange.** Line selected markups up by their left, center, right, top, middle or bottom edges (one on its own, or one group, lines up with the page), or **center them on the page**.
- **Shift keeps it straight.** Lines, arrows, measurements, a line's ends and moves go across, up and down, or at 45°.
- **Copy and paste markups.** `Ctrl+C` / `Ctrl+X` / `Ctrl+V`, pasted where the pointer is, also into another tab. Text copied from another program pastes as a note.
- **Open a page in a new tab or split view.** Right-click a page in the thumbnails or overview. A new tab is another view of the same document, sharing its markups; tabs on one document show their page.
- **One window.** Opening a PDF while Greenline is running (double-click, Open with, or Google Drive's **Open with Greenline**) opens it in a new tab of the window already open, which comes to the front, so files straight from Drive can sit side by side in split view. `greenline --new-window <file>` still opens a separate window.
- **Exports say they're done.** A notice in the corner names the file, with **Open** and **Show in folder** (PDF exports, smaller copies, comment and measurement lists). A failed export stays up until closed.
- **`Shift+I` inserts an image.**
- A note placed with a click (`T`) starts its text at the click, not below it.
- Notes running off the edge of a page still show past it on screen.
- **My toolbar.** **Panels ▸ My toolbar…** adds a row of buttons you pick, in your order: tools, and actions such as insert, delete or rotate a page, undo, flatten, bring to front, split and export.
- **Rotate pages.** 90° clockwise, 180° or 90° counterclockwise from a page's right-click menu (several at once in the overview); markups turn with the page and exports come out turned.
- **Ellipses and circles** (`B`). `Shift` draws a circle, and a square with the rectangle tool.
- **Callout and arrow ends.** Arrow, open arrow, dot, open dot, dash, slash or none, from the sample beside the line type.
- **More leaders and corners.** `Ctrl+click` with a callout selected adds another leader; with a polyline or polygon, a corner (`Ctrl+click` a corner to take it away).
- **Flatten, Erase and Snapshot.** Right-click markups to flatten them into the sheet. The **Erase** tool whites out part of the sheet and its flattened markups but not the other markups. Comments already in the PDF (from Bluebeam or Acrobat) aren't erased: they can look erased in Greenline but stay in exports. **Snapshot** copies part of the sheet to the clipboard as a picture, and `Ctrl+V` pastes a picture as an image markup.
- **Stack order.** Bring to front, forward, backward or to back (`Ctrl+]` / `Ctrl+[`, `Shift` for front / back), in **Arrange** and the right-click menu.
- **Paste in place** (`Ctrl+Shift+V`): markups land where they were copied from.
- **Split screen** shows each side's file name; drag a tab onto a side, or ⇄ to swap them.
- **Arrange lines callouts up by their text boxes**, not their arrows.
- **A selected group shows one outline**, not one round each piece.
- **Markups dragged off the sheet** can be picked and moved back.
- **The scale window warns when a scale region doesn't match the scale written inside it** (a ½" region on a 1½" detail, say), with a one-click fix.
- **Faster opening.** Thumbnails are kept on disk and made in parallel, so a 50-sheet set's thumbnails come in about three times faster the first time and at once after that.
- "Center", not "centre", throughout.
- For agents: `callout` and `text` ops take `box_height`, `fit`, `align` and `valign`; `callout` and `arrow` take `end`; there's an `ellipse` op.

Press `F1` in the app for all shortcuts, your name on exported comments, appearance, and the pattern library folder.
