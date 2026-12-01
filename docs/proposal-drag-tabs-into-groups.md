# Proposal: drag tabs into groups

Status: **proposed** (2026-12-01), not implemented. Written before the tab-groups
change landed on `main`, so it describes the interaction, not code against a
specific commit. Re-read against the groups implementation before building.

Context: tab groups show as badges above the tab line. Today a tab joins a group
only through whatever the groups change provides (no drag). This proposal adds
dragging a tab onto a group badge, plus a menu path that does the same without a mouse.

---

## 1. The interaction

- **Start a drag from a tab.** Mouse down on a tab, then move past the system drag
  threshold (`SystemParameters.MinimumHorizontalDragDistance` /
  `MinimumVerticalDragDistance`) with the button held. Below the threshold it stays
  a click, so selecting and middle-click-to-close are unchanged.
- **Drop on a group badge** moves the tab into that group. The badge highlights while
  a dragged tab is over it (accent outline or fill), and the cursor shows Move.
- **Drop on the plain tab line** (outside any group) takes the tab out of its group.
- **Drag within a group** reorders tabs in that group. Optional; worth it if reordering
  is already supported in the plain tab line.
- **Escape cancels**, standard `DoDragDrop` behavior.
- **Pinned tabs:** decide whether a pinned tab can join a group. The simplest rule is
  that pinned is its own row and doesn't take part (refuse the drop, no highlight).

## 2. A non-mouse path

Right-click a tab and choose **Move to group ▸**, with the existing groups listed,
plus **New group…** and **Remove from group**. That covers small badges that are hard
to hit, the keyboard, and anyone who doesn't discover drag-and-drop.

## 3. Mechanics (WPF)

- **Drag source:** `PreviewMouseLeftButtonDown` records the start point and tab;
  `PreviewMouseMove` checks the threshold and calls
  `DragDrop.DoDragDrop(tab, new DataObject("ArtifactViewer.Tab", entry), DragDropEffects.Move)`.
  Use a private data format so dropping a tab never looks like a file drop.
- **Targets:** badges and the tab line get `AllowDrop="True"` with
  `DragEnter` / `DragOver` / `DragLeave` / `Drop`. `DragOver` sets `Effects = Move`
  only when the data is the private tab format.
- **Keep the existing file drop working.** The window already accepts files dropped
  from Explorer (`Window_Drop`, `DragDropEffects.Copy`). The tab handlers should mark
  tab drags `Handled` and leave file drops alone, and `Window_Drop` should ignore the
  private format.
- **Drag preview (optional):** a ghost of the tab under the cursor needs a custom
  adorner on the window's adorner layer. Skipping it is fine; the badge highlight is
  enough feedback.

## 4. State

- The tab's group is saved wherever the groups change keeps membership, so it survives
  restarts.
- **`tabs.json` gains a `group` field** per tab (`null` when ungrouped), so the control
  channel and Claude Code can see which group a tab is in ("the reports in group X").
  Update `CLAUDE-PROMPT.md` to mention it.

## 5. Tests and checks

- Click, middle-click and right-click on a tab behave as before (no accidental drags).
- Drag onto a badge, onto the plain line, and Escape mid-drag.
- Dropping a file from Explorer still opens it; dropping a tab outside the window does
  nothing.
- Restart: the group survives, and `tabs.json` shows it.

## 6. Out of scope

Dragging a tab out of the window to make a new window, dragging between two running
instances, and dragging badges to reorder groups.
