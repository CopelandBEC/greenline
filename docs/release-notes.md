Greenline 2.4.0-rc.1 — fast PDF markup for drawing, spec and deck review.

This is a release candidate for 2.4.0. For day-to-day work, 2.3.1 remains the current stable release. Installing this replaces the Greenline you have; reinstall 2.3.1 to go back (your markups are kept either way).

**Install (Windows 10/11, 64-bit):** download `Greenline-2.4.0-rc.1-setup.exe` below and run it. No admin rights needed; it installs for you only. Installing over Redline or an earlier Greenline keeps your markups.

**New in 2.4.0**
- **Lasso select**: with Select, hold `Alt` and drag on an empty part of the page to draw a loop. The markups wholly inside it are selected, with the rest of any group they belong to (`Ctrl` or `Shift` adds to the selection).
- **Box select by direction**, as in CAD and Revu: drag a box to the right to select only the markups wholly inside it, or to the left (drawn dashed) to select every markup it touches. Both show what they'll catch before you let go. *Change:* a box dragged to the right used to take anything it crossed. Match format (`Q`) boxes follow the same rule.
- **Extract pages**: right-click a page thumbnail ▸ Extract page… (or pick pages in the overview, or find "Extract page" with `Ctrl+K`) saves just those pages as a new PDF, with their markups (editable, as in an editable export) and their scales.
- **Bring forward / Send backward one layer** are now in `Ctrl+K` and can go on the tool panel (keys `Ctrl+]` and `Ctrl+[`, as before).

**Fixes**
- **Form entries and bookmarks of pages left out are removed.** A file saved without some of its pages (an extract, an export after deleting pages, or a smaller copy) used to keep those pages' form-field entries and bookmarks inside it. They're now removed, and a password-protected PDF stays protected. (A tagged PDF, such as one saved from Word, can still hold the left-out pages' text in its accessibility tags; that's next.)

**Known limitations**
- Line types with symbols (fence, insulation and the like) look as Greenline drew them, but editing such a line in Revu redraws it as a plain line. Dashed and dotted line types carry over.
- Highlights arrive in Revu and Acrobat as see-through rectangles, so they can be moved; they aren't tied to the text under them there.
- Reshaping a hatched shape in Revu can drop a hatch Revu doesn't have in its library. Greenline keeps the hatch when the file comes back.
- Signature fields, password fields and buttons that run scripts aren't filled in (a password would otherwise be kept in the markups file and the export).
- Editing a polyline length or an area measurement in Revu can hide its value on the sheet there. Revu still measures it, and Greenline shows it again when the file comes back. Straight measurements keep theirs.
- A measurement edited in Revu can show its value in Revu's own format. Back in Greenline, it reads as before.
- Greenline keeps one scale per sheet or detail. A measurement recalibrated on its own in Revu comes back using its sheet's or detail's scale.
- A sheet replaced in Revu by another of the same size, in the same place and still holding its Greenline markups, keeps the old sheet's scales. Check the scale after replacing a sheet with a revision.

Press `F1` in the app for the help guide and settings.
