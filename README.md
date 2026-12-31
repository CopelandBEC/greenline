# Greenline

Fast, native PDF markup for senior review of drawing sets, specs and decks. Built by [Copeland Building Envelope Consulting](https://copelandbec.com) for its own reviews, in CopelandBEC colors. Rust + egui + PDFium, for Windows and Linux. (Called Redline before 1.3; installing over it keeps your markups.)

## Install

**Windows:** run `Greenline-<version>-setup.exe` from the [latest release](../../releases/latest). Per-user install, no admin rights. Installers from 2.3.1 on are code-signed by Copeland Building Envelope Consulting, Inc.; earlier ones aren't, so SmartScreen may warn on those: **More info → Run anyway**. It adds Start-menu (optional desktop) shortcuts and "Open with → Greenline" for PDFs without changing your default PDF app.

**Linux:** `scripts/fetch-pdfium.sh && cargo build --release`, then run `target/release/greenline file.pdf` (and `target/release/greenline-cli` for the command line).

## Use

| Key | Action |
|---|---|
| `C` | Callout: press on the target, drag to where the note goes (click = quick note) |
| `Ctrl+click` with a callout selected | Add another leader: arrowhead at the click, tail at the first leader's bend; drag a tip to adjust |
| `T` `K` `R` `B` `H` | Text box, revision cloud, rectangle, ellipse, highlight; `Shift` while drawing makes a square or circle |
| `A` `L` `P` | Arrow, line, pen. The arrow sample beside the line type sets how callouts and arrows end: arrow, open arrow, dot, open dot, dash, slash or none |
| `Ctrl+click` with a polyline or polygon selected | Add a corner on a side; `Ctrl+click` a corner to take it away |
| `N` / `Shift+N` | Polyline / polygon: click the corners, double-click the last one or press `Enter` to finish; the first point is marked and the line snaps to it, so clicking it closes the shape as a polygon |
| `D` `E` | Measure a length or an area: click the points, double-click or `Enter` to finish (drag for one segment or a rectangle); `Shift` squares a point to the last |
| `U` | Scale for measuring: pick the drawing scale, use one written on the sheet, calibrate on a known dimension, or add a region for a detail at its own scale. A reduced or scanned set needs calibrating |
| `V` / `Esc` | Select: move, resize, double-click or `Enter` to edit text. Right-click a markup to cut, copy, delete, restack (`Ctrl+]` / `Ctrl+[`, with `Shift` to the front / back), flatten or group it |
| Flatten, Erase, Snapshot | **Flatten** (right-click) makes markups part of the sheet: drawn under the others and no longer picked. The **Erase** tool (tool menu) whites out part of the sheet and its flattened markups, leaving the rest: a flattened export has what was there taken out for good, an editable one only covers it (comments already in the PDF, from Bluebeam or Acrobat, stay over it, on screen and in exports). **Snapshot** copies part of the sheet (with flattened markups) to the clipboard as a picture; drag a box or click out an outline |
| `Ctrl+Shift+V` | Paste in place: markups where they were copied from. `Ctrl+V` with a picture on the clipboard pastes it as an image markup |
| `Ctrl+B` / `Ctrl+I` / `Ctrl+U` | Bold / italic / underline: while typing, the words selected (or what you type next); otherwise the whole of the selected notes (also the **B I U** buttons) |
| `1`–`6`, `[` `]`, `{` `}` | Color (CopelandBEC medium green by default, then red, blue, black, orange, yellow), line width, text size; the swatch beside the colors sets a fill, its opacity and a hatch; the sample beside the width picks a line type (dashed, dotted, or from the pattern library) |
| Pattern library | Bluebeam line type (`.blx`) and hatch (`.bhx`) files: import your own from the line type and hatch lists, or point Settings (`F1`) at the team folder, whose `Patterns` folder holds your firm's standards; markups keep their pattern, so they draw the same elsewhere |
| Set as default | Right-click a markup ▸ **Set as default** (or `Ctrl+K`): new markups of its kind take its color, width, fill, line type, ends, hatch and text settings, kept after a restart; **Forget default** lets it go |
| Save as tool | Select markups (a typical note, a callout with its cloud), right-click ▸ **Save as tool**: they're kept under **Tools** in the Stamps pane (`I`), placed again in one click, centered where you click, in the same places relative to each other; `Ctrl+K` finds them by name. Right-click a tool to rename, reorder or remove it; **Share…** saves them, with their pictures, as a set for the team folder's `Tools` |
| Count and sequence | Right-click a tool ▸ **Count…**: each time it's placed is a numbered mark (placing goes on, click after click, until `Esc`), and the status bar shows how many are on the page and in all. **Label each mark** puts a prefix, the number and a suffix (`T-1`, `T-2`…) in its subject, and a note's `{n}` becomes the label; numbers can start anywhere and start again on each page. Numbers stay as placed; **Renumber** (right-click, or `Ctrl+K`) puts them in reading order |
| Keyboard shortcuts | Settings (`F1`) ▸ **Keyboard shortcuts** lists every command with its key: click one and press the key you'd like (a key another command had is taken from it, and keys for moving about, typing, colors and the clipboard stay as they are), **No key** takes it away, **Put back** gives back its own. The guide, `Ctrl+K`, the menus and the tool panel show the keys as you've set them |
| Team folder | One shared folder for the firm (Settings, `F1`), on a synced drive: its `Patterns` (`.blx`, `.bhx`), `Templates` (PDFs, subfolders as groups), `Stamps` (PNG or JPEG seals, listed in the Stamps pane under Team), `Tools` (tool sets made with **Share…** in the Stamps pane, listed there and in `Ctrl+K`), `panel.json` (the firm's tool panel, saved with **Share…** in Customize tool panel: what the panel starts with, followed until someone changes their own), `words.txt` (words the spell check takes) and `staff.txt` (who can be tagged in a reply: `Name <email>` a line) show for everyone pointed at it. Greenline only reads it |
| Notify | `Ctrl+K` ▸ Notify writes up what's new in a document's replies (since it was last sent, today, or a week back) for those tagged: **Email…** opens your mail app addressed to them, **Copy** puts it on the clipboard for Slack. Greenline sends nothing itself |
| `S` `O` `M` `G` | Thumbnails, overview, markup list, go to page. The markup list's filter box takes words and terms (`author:sean page:2-5 type:cloud subject:flashing color:red is:locked has:comment count:test is:counted`, `-` in front to leave out); its ⏷ sorts it by page, type, subject, author or date and adds those details under each row; its CSV holds what it lists |
| `W` / `F` / `Z` | Fit width / fit page / zoom to the selected markups — or click the zoom % in the status bar for fit, actual size and presets |
| `Ctrl+F` | Find text in the document: matches are highlighted on the sheets; `Enter` / `F3` next, `Shift` for previous, `Esc` closes |
| Tabs | Opening another PDF opens it in a new tab (the strip appears once two are open); `Ctrl+Tab` / `Ctrl+Shift+Tab` switch, `Ctrl+W` or middle-click closes, drag a tab to reorder; each keeps its own markups, view and undo |
| `\` | Split screen: two places side by side, each with its own zoom. Click a pane to work there (scrolling over the other one scrolls it without switching); drag the line between them to give one more room, and double-click it to even them; pick a tab while a pane is active to show another document in it, and click the other document's tab (marked ⬌) or pane to switch back. Each side's file name shows above it; drag a tab onto a side to show it there, ⇄ swaps the sides, and right-clicking that bar makes the sides scroll together (same page, or same place and zoom) |
| `Ctrl+Shift+T` | Tool panel: buttons for the tools and actions you use most, for working by mouse. Off until turned on; drag its grip to any edge or leave it floating, and right-click the grip to pick its buttons (and put lines between them) or show names |
| `Ctrl+K` | Find a command: type a few letters ("rotate", "match", "seal") and press `Enter`; each command shows its shortcut |
| `Ctrl+R` / `Ctrl+Shift+R`, `Ctrl+Shift+H` / `J` | Rotate the selected markups 90° either way; flip them across or up and down |
| `Q` | Match format: select a markup, press `Q`, then click others (or drag a box round them) to give them its look |
| `Shift+D` | Dimension, not to scale: a dimension line whose value you type |
| `Shift+L` | Break line: drag across the drawing, then click the side to hide; the hidden part is grouped with the line |
| Forms | Click a PDF's own form field to type into it, tick it or pick from its list; `Tab` goes to the next. Values are kept with your markups and go into exports |
| Pages | Drag a thumbnail (sidebar or overview) to move the page; right-click one to insert a blank page or pages from another PDF before or after it, rotate it (90° either way or 180°), or delete it. In the overview, `Ctrl+click` / `Shift+click` / `Ctrl+A` pick several pages to drag or delete (`Del`) together. Markups go with their pages, `Ctrl+Z` undoes it, and exports follow the new order |
| `Ctrl+N` | New document: blank (Letter to ARCH E or A4–A1, portrait or landscape, up to 200 pages) or a copy of a template (your own, or the team folder's `Templates`), saved where you choose. New never replaces a file; if markups are still saved for a PDF that's gone from there, it asks, and starting fresh sets them aside |
| Drop an image | A PNG or JPEG dropped on a sheet is placed there as a markup, full color (tool menu ▸ **Insert image…** too); resize it by its corners |
| `I` | Stamps: seal and signature images (PNG/JPEG) and the date; place them, then copy the set to the same spot on other sheets |
| `Ctrl+G` / `Ctrl+Shift+G` | Group / ungroup the selection (Alt+click picks one piece of a group) |
| Arrows | With a selection: nudge it (`Shift` for bigger steps); otherwise previous/next page and scroll |
| `Ctrl+E` / `Ctrl+Alt+E` | Export flattened / editable PDF next to the original (placed photos go in as compact JPEGs; an editable PDF's notes, callouts, arrows, shapes and measurements are native annotations that can be edited in Bluebeam Revu (measurements keep their scale there), and it carries its markups, so opened in Greenline again, anywhere, they come back as markups, with the edits made in Revu); **Export → Measurements (CSV)** lists every measurement's length, area, width and height for a takeoff (written-in dimensions, `Shift+D`, are left out); **Export → Smaller copy** writes `<name>_smaller.pdf` with big scans and photos brought down to 200 dpi and recompressed, and names any page worth a second look |
| `Alt+Enter` | Properties of the selected markups beside them: subject, comment, author and dates, typed in there (they go out to Revu with an editable export, and come back), and the markup's replies, a thread to add to (`Ctrl+Enter` posts; `@` tags someone on the team folder's staff list, and the list's filter finds them with `tag:name` or `tag:me`; an editable export writes them as comment replies, which Revu and Acrobat show, and takes back replies edited, deleted or added there when the export is opened without saved markups of its own; cut and paste keeps them, a copy starts its own); **Pin** keeps them open as a pane at the side |
| `F1` | Help: a short guide by topic with each one's keys, and a search across them. Its Settings page has your name (put on the markups you make, with the date, and shown in the markup list and comment list), appearance (light, dark — soft cool grays — or follow the system), the wheel (scroll or, as in Revu, zoom, and its speed) and how documents open (fit width, fit page or actual size), spell check, and the team folder |

Markups autosave (`%APPDATA%\Greenline` on Windows, `~/.local/share/greenline` on Linux; an old Redline folder is moved there on first launch); the source PDF is never modified (moved, inserted and deleted pages are kept with the markups, and exports come out in that order). Stamp images are copied into `images/` there, so placed stamps keep working if the original file moves.

## Agents and scripts

`greenline-cli` (installed next to the app; the installer can put it on your PATH) lets an AI agent or a script work on a drawing set. It can:

- read sheets: text with positions, vector lines, and renders with a coordinate grid;
- fit outlines to the drawn lines;
- set scales, and measure and mark up in batches.

Everything an agent adds is a **proposal**. It appears in Greenline for you to accept or reject, and never goes straight into your markups. Have the agent run `greenline-cli guide` first; [`docs/agents.md`](docs/agents.md) is the same guide.

Example jobs: "review sheets A3.0–A5.1 and cloud any air or water barrier discontinuities", or "outline every window on the elevations, measure them and give me a takeoff spreadsheet".

An agent with a shell (Claude Code, Codex) uses the command line directly and does best when it writes a script. A chat client without a shell can use the same commands as MCP tools: add a server whose command is `greenline-cli mcp`, for example `claude mcp add greenline -- greenline-cli mcp`.

## Build and release

CI (`.github/workflows/build.yml`) tests on Linux and Windows, builds `greenline.exe`, and packages the Inno Setup installer (`installer/greenline.iss`) as a workflow artifact. Merging a new version to `main` releases it: once the tests pass, `scripts/tag-release.sh` tags that commit and starts the build on the tag (pushing a `v*` tag by hand also releases). The tag's build publishes a GitHub release with the installer, using `docs/release-notes.md`; once the repository variable `SIGN_RELEASES` is `true`, the programs and installer are signed first and only a signed build is published. Bump `version` in `Cargo.toml`, `greenline.rc` and the installer default together, with the release notes, and only when it's time to release. A version with a pre-release part (`2.0.0-rc.1`) publishes as a GitHub pre-release; Windows file versions drop that part (`2.0.0`).

After changing dependencies, run `scripts/third-party-licenses.sh` (needs `cargo install --locked --features cli cargo-about`) to regenerate `THIRD-PARTY-LICENSES.html`, which the installer ships alongside our licences, PDFium's and Montserrat's.

## Roadmap

**2.3** makes Greenline's markups editable in Bluebeam Revu: an editable export writes text boxes, callouts, arrows, shapes, highlights and measurements as native annotations, with each sheet's drawing scale, and edits made in Revu come back when the file is opened in Greenline again. It also adds the tool panel and command finder, PDF forms, break lines, spell check, templates and the rest of the team's requests.

**Next:** the requests coming in from reviewers using it day to day, such as callout leaders from any side of the box.

## Contributing

Greenline is provided as-is. Issues are turned off, and pull requests are not being accepted: the source is published so you can read it, build it and modify it for your own use, under the licence below.

## No warranty

Except as required by applicable law or agreed to in writing, Greenline is free software provided **"as is", without warranty of any kind**, express or implied, including the warranties of merchantability, fitness for a particular purpose and non-infringement. You use it at your own risk. In no event will Copeland Building Envelope Consulting, Inc. or the contributors be liable for any claim, damages or other liability, whether direct, indirect, incidental, special or consequential, arising from the software or its use, including lost or corrupted files or markups, missed or incorrect markups, and decisions made from its output. The full terms are in the [MIT](LICENSE-MIT) and [Apache-2.0](LICENSE-APACHE) licences, which govern.

Greenline is a markup tool, not a professional service. Using it creates no consultant, engineering or other professional relationship with CopelandBEC, and nothing it shows or exports is professional advice. Measurements and quantities depend on the drawing's own scale and accuracy and on how the user calibrated and placed them. Check them against the dimensions on the drawings before relying on them. Keep your own copies of anything that matters.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Copyright (c) 2026 Copeland Building Envelope Consulting, Inc.

The licence covers the code. Apart from the reasonable attribution Apache-2.0 allows, it grants no rights to the Copeland, CopelandBEC or Copeland Building Envelope Consulting names, logos or branding. If you distribute a modified version, don't present it as an official CopelandBEC product.
