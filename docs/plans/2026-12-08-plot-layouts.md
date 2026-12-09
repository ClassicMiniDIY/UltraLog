# Plot layouts (issue #124)

Status: implemented in 3.3.0.

## Problem

Every session the reporter rebuilds the same view by hand: switch to stacked plots, create the
plot areas, add the channels to each one, and drag each plot to a height that fits the screen.
They asked for a saved "plot template" that restores that view in one step.

## Decisions

- **D1 — Name.** The UI calls it a *plot layout*. "Template" already means a computed-channel
  template (`ComputedChannelTemplate`), and two kinds of template in one panel would confuse.
- **D2 — Storage.** A global library in `{config_dir}/plot_layouts.json`, beside
  `computed_channels.json`, written at once on every save or delete. It is not a field of
  `UserSettings`: settings are written on eframe's ~30 s auto-save, so a crash would lose a
  layout the user just saved, and a list of layouts would make the three-place settings sync
  carry a collection it does not need.
- **D2a — Never lose a file it could not read.** An unreadable file (I/O error, not UTF-8, bad
  JSON) is copied to `plot_layouts.json.bak` and a toast names the copy; if the copy fails, the
  library refuses to save. A UTF-8 BOM is accepted. A file from a newer format version loads
  read-only. Each save or delete re-reads the file first, so two running copies merge by name.
  Writes go through a per-process temp file, `sync_all` and a rename.
- **D3 — Channels are stored by name, never by index.** A layout is applied to other logs, where
  indices differ. Each entry keeps the raw channel name and a `computed` flag.
- **D4 — Name resolution** on apply, against the tab's own file (log A), first hit wins:
  1. exact name;
  2. same name, case-insensitive;
  3. same `pair_key` (normalized display name when field normalization is on, case-insensitive).
     This is the rule log compare already uses, so a layout saved on one ECU applies to another
     where normalization maps both names to the same channel.
  A computed entry resolves only to a computed channel already applied to that file, by template
  name. Applying a layout never creates computed channels: their bindings need the user.
- **D5 — Apply replaces the view.** The tab's selected channels are cleared, its plot areas are
  rebuilt from the layout (names, pixel heights, collapsed state), and its plot mode is set to
  the layout's. Log B stays chosen; `insert_channel` re-adds each log-B partner, so compare pairs
  come back as usual.
- **D6 — Caps still apply.** At most 10 plot areas, `MAX_CHANNELS_PER_PLOT` per plot,
  `MAX_TOTAL_CHANNELS` in stacked mode and `MAX_CHANNELS` in single mode, counted in units (a
  compare pair is one). A hand-edited file cannot exceed them; extra entries are skipped and
  reported.
- **D7 — Report what did not match.** The apply toast says how many channels were added and
  names up to five that the log does not have. Two entries that resolve to one channel count once.
  *Delete* takes two clicks. A layout that matches nothing still applies its
  plot areas, so the user sees the structure.
- **D8 — Save.** Saving from a tab records log-A channels only (log B follows from pairing) in
  plot order. A name that already exists is replaced in place. Saving with no channels is
  refused.

## Format

```json
{
  "version": 1,
  "layouts": [
    {
      "name": "Boost check",
      "stacked": true,
      "plots": [
        { "name": "Plot 1", "height_px": 260.0, "collapsed": false,
          "channels": [ { "name": "RPM" }, { "name": "Boost", "computed": false } ] }
      ]
    }
  ]
}
```

Unknown fields are ignored and missing ones default, so later versions can add fields without
breaking older files.

## UI

Tool Properties → Log Viewer, under *Plot mode*: a *Plot layouts* section with a layout picker,
*Apply* and *Delete*, and a name field with *Save*. Strings are in all locale files under
`layouts.*`.

## Not in this change

- Auto-applying a default layout to new tabs.
- MCP/IPC commands for layouts.
- Import/export of a layout file from the UI (the JSON file can be copied by hand).
