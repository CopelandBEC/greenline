Greenline 2.4.0-rc.3 — fast PDF markup for drawing, spec and deck review.

This is a release candidate for 2.4.0. For day-to-day work, 2.3.1 remains the current stable release. Installing this replaces the Greenline you have; reinstall 2.3.1 to go back. Your markups are kept either way, but if you change, export or make a smaller copy of a document in 2.3.1, its saved markups lose what's new in 2.4: locks, authors, dates, subjects, comments, replies and count numbers.

**Install (Windows 10/11, 64-bit):** download `Greenline-2.4.0-rc.3-setup.exe` below and run it. No admin rights needed; it installs for you only. Installing over Redline or an earlier Greenline keeps your markups.

**New in 2.4.0**
- **Lasso select**: with Select, hold `Alt` and drag on an empty part of the page to draw a loop. The markups wholly inside it are selected, with the rest of any group they belong to (`Ctrl` or `Shift` adds to the selection).
- **Box select by direction**, as in CAD and Revu: drag a box to the right to select only the markups wholly inside it, or to the left (drawn dashed) to select every markup it touches. Both show what they'll catch before you let go. *Change:* a box dragged to the right used to take anything it crossed. Match format (`Q`) boxes follow the same rule.
- **Extract pages**: right-click a page thumbnail ▸ Extract page… (or pick pages in the overview, or find "Extract page" with `Ctrl+K`) saves just those pages as a new PDF, with their markups (editable, as in an editable export) and their scales.
- **Cut content** (`Shift+X`): drag a box or click out an outline, and that part of the sheet goes to the clipboard as a picture and is erased where it was. `Ctrl+V` pastes it where it should go, at the same size. It moves as a 200 dpi picture (less for areas over 20 in.), not as editable line work. Flattened markups in it go with it; other markups stay, and comments already in the PDF are pictured but not removed.
- **Snap** (`F8`, on by default): the measuring and line tools catch the drawing's line ends, the ends and corners of lines and shapes, and points along drawn lines near the pointer. A small square shows the catch. Holding `Shift` skips it and keeps the line straight (across, up and down, or 45°).
- **Lock** (`Ctrl+L`): a locked markup can be selected and read but not moved, resized, restyled or deleted. Editable exports mark it locked for Revu and Acrobat, and it comes back locked.
- **Rotate pages…**: turn a range of pages (`all`, or something like `1-3, 7`), or only the odd or even ones, 90° either way or 180°, in one step. In `Ctrl+K`, the tool panel, and a thumbnail's right-click menu.
- **Bring forward / Send backward one layer** are now in `Ctrl+K` and can go on the tool panel (keys `Ctrl+]` and `Ctrl+[`, as before).
- **Markup properties** (`Alt+Enter`, or right-click ▸ Properties): each markup has an author (your name, set in `F1` ▸ Settings), created and modified dates, a subject and a comment. They appear beside the selection, where you can type the subject, comment and author (a note's or measurement's text is its comment), and **Pin** keeps them open at the side. They go to Revu and Acrobat with an editable export, and changes made there come back.
- **Replies**: in Properties, a thread of replies under any markup (`Ctrl+Enter` posts one). An editable export writes them as comment replies that Revu and Acrobat show, and replies edited, deleted or added there come back.
- **@tags and Notify**: type `@` in a reply to tag someone on the team's staff list. **Notify** (find it with `Ctrl+K`) writes up what's new since you last sent it and opens an email to the people tagged, or copies it for Slack. Greenline itself sends nothing.
- **Markup list filter and sort**: a filter box above the list takes words, or terms such as `author:sean`, `page:4`, `has:reply`, `tag:me` or `count:outlets` (`-` leaves them out). The ⏷ menu sorts by page, type, subject, author or date, and picks the details shown under each row. The list's CSV button saves what it shows. *Change:* the comment list CSV gains Subject, Author, Date and Replies columns.
- **Team folder** (`F1` ▸ Settings): point everyone at one shared folder, on a synced drive. Its `Patterns`, `Templates`, `Stamps`, `Tools`, `words.txt` (spell check), `staff.txt` (who can be tagged) and `panel.json` (the team's tool panel) show for everyone. Greenline only reads it. It takes over from the separate pattern library and templates folder settings (folders already chosen there are still read until cleared).
- **Set as default** (right-click a markup): its look becomes its tool's from then on, for color, width, line type, fill, text size and the rest (**Forget default** stops keeping it: width and text size go back right away; color, fill and line type stay until you restart Greenline).
- **Save as tool** (right-click): the selected markups, such as a typical note or a callout with its cloud, are kept under **Tools** in the Stamps pane (`I`, now "Tools & stamps"): click one, then click the sheet to place it. `Ctrl+K` finds them by name. **Share…** in the pane saves your tools as a set for the team folder's `Tools`.
- **Count and sequence**: right-click a saved tool ▸ Count… to number what it places (a prefix and suffix, a start, and optionally a fresh count on each page). Placing goes on until `Esc`, and the status bar shows the count while placing or with marks selected. **Renumber** (right-click, or `Ctrl+K`) puts the numbers back in reading order after marks move or are deleted.
- **Keyboard shortcuts** (`F1` ▸ Settings ▸ Keyboard shortcuts): give any command another key, or none (keys such as those for moving about, typing, colors, the clipboard and tabs stay as they are). The guide, `Ctrl+K`, the menus and the tool panel show your keys.
- **Tool panel**: put lines between buttons where you like (Customize tool panel). **Share…** there saves your panel as `panel.json`; in the team folder, it's the panel people start with, and anyone can pick it in Customize tool panel.
- **Split screen sides can scroll together**: right-click the bar over them to keep both on the same page, or on the same view.
- **Wheel settings** (`F1` ▸ Settings): the wheel can zoom instead of scroll, as in Revu (`Ctrl`+wheel then scrolls), with a speed setting, and you can choose how documents open: fit width, fit page or actual size.

**Fixes**
- **Snapshot says why when it can't reach the clipboard**, and tries again for a moment when another program is holding it. It used to say "copied" even when the copy failed.
- **Light or dark follows Windows' own setting** (the default; choose one in `F1` ▸ Settings), and changes when Windows does. Greenline also has a new icon.
- **Form entries and bookmarks of pages left out are removed.** A file saved without some of its pages (an extract, an export after deleting pages, or a smaller copy) used to keep those pages' form-field entries and bookmarks inside it. They're now removed, and a password-protected PDF stays protected. (A tagged PDF, such as one saved from Word, can still hold the left-out pages' text in its accessibility tags; that's next.)

**Known limitations**
- Line types with symbols (fence, insulation and the like) look as Greenline drew them, but editing such a line in Revu redraws it as a plain line. Dashed and dotted line types carry over.
- Highlights arrive in Revu and Acrobat as see-through rectangles, so they can be moved; they aren't tied to the text under them there.
- Reshaping a hatched shape in Revu can drop a hatch Revu doesn't have in its library. Greenline keeps the hatch when the file comes back.
- Signature fields, password fields and buttons that run scripts aren't filled in (a password would otherwise be kept in the markups file and the export).
- Editing a polyline length or an area measurement in Revu can hide its value on the sheet there. Revu still measures it, and Greenline shows it again when the file comes back. Straight measurements keep theirs.
- A measurement edited in Revu can show its value in Revu's own format. Back in Greenline, it reads as before.
- Greenline keeps one scale per sheet or detail. A measurement recalibrated on its own in Revu comes back using its sheet's or detail's scale.
- Changes made in Revu to an editable export you've already opened in this version of Greenline come in when you open it again. Where a markup was changed in both, your Greenline edit is kept, and the status bar names those markups. They don't come in if pages were added, removed or moved in the file in Revu, or in Greenline; the status bar says so in the first case.
- A sheet replaced in Revu by another of the same size, in the same place and still holding its Greenline markups, keeps the old sheet's scales. Check the scale after replacing a sheet with a revision.

Press `F1` in the app for the help guide and settings.
