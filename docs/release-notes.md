Greenline 2.3.1 — fast PDF markup for drawing, spec and deck review.

**Install (Windows 10/11, 64-bit):** download `Greenline-2.3.1-setup.exe` below and run it. No admin rights needed; it installs for you only. Installing over Redline or an earlier Greenline keeps your markups.

**New in 2.3.1**
- **Code-signed for Windows.** The installer, Greenline itself, the command line and the PDF engine are signed by Copeland Building Envelope Consulting, Inc. Windows 11's Smart App Control should let it run, and the "Windows protected your PC" warning goes away once Microsoft has seen enough downloads of the new version. In the setup file's Properties, the Digital Signatures tab shows our name.
- **Duplicate a page with its markups**: right-click a page thumbnail ▸ Duplicate page (or find "Duplicate page" with `Ctrl+K`, or put it on the tool panel). The copy goes right after the page, turned the same way, with copies of its markups and scales. With pages picked in the overview, all of them are copied, after the last picked page. One undo step.
- **Size a note from any side or corner**: text boxes and callouts have handles on all four sides and corners, with resize cursors.
- **Fit box to text** (`Alt+Z`, also in the text-size menu and `Ctrl+K`): the selected notes' boxes are drawn tight around their text (as narrow as the longest line, as tall as the text).

**Better round trips with Bluebeam Revu**
- **Drawing scales stay on a sheet you've stamped or signed in Revu.** Flattening a stamp or signature onto a page used to make Greenline lose that page's scales when the file came back, so its measurements showed "no scale". A page that's still where it was, the same size and still has its Greenline markups now keeps its scales. (A page drawn on in Revu with none of its Greenline markups left can't be told for sure, so it still loses them.)
- **Hatches keep their direction** when the shape is edited in Revu. A diagonal hatch used to flip the other way.
- **Measurements use ' and "**: Revu now gets feet and inches as `'` and `"`, so it should show 1'-11 1/8" rather than "1 ft 11 1/8 in".
- Markups in editable exports now carry the date they were made, shown in Revu's and Acrobat's comment lists.
- Security and library updates (file dialogs, PDF engine bindings and others).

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
