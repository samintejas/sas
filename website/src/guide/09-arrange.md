# The timeline
> Where regions become a song.

![Regions on the timeline, two of them selected](arrange)

## Cut, move, join

| Press | What happens |
|---|---|
| Ctrl+E | splits at the playhead, or at the edges of a time selection |
| Ctrl+J | joins regions into one that sounds the same, even if they came from different places |
| Ctrl+D | duplicates right behind |
| Alt+D | duplicates as linked copies |
| Ctrl+L | loops over the selection |
| Z, X | zooms to the selection, and back |

Drag a region's edge to trim it or let it repeat. Hold **Alt** to leave the grid. Dropped over another region, it trims or replaces what is under it. Undo has no surprises: one gesture is one step.

## Sections

Name parts of the song in the lane above the ruler. Drag a section and all its music moves with it, automation and tempo included, while the rest of the song closes up and makes room. **Ctrl+D** duplicates a whole section. **Ctrl+I** inserts silence, and **Ctrl+Shift+Delete** cuts a stretch of time out of every track.

## Blocks: modules on the timeline

Give a module a row and it works only inside the blocks you draw. An effect lets the sound through outside them, an LFO rests, a note maker stays silent.

- Draw a block for a tape effect over the last two bars, and it is there for two bars.
- Put three euclids on one track and give each its own blocks. The pattern changes on the timeline, where you can see it.
- Echoes and reverbs ring out past the end of their block, and an LFO starts over at the beginning of its own.

Blocks belong to the region they are in, so they move, cut and loop with it.

## Automation

Click a knob in the patch and its lane opens under the track. Click the lane to add points, drag them, and **Alt**-drag between two to bend the curve.

Gain, pan and sends run along the whole song. The lanes of knobs and macros belong to regions, so what you draw loops and moves with the music. Regions in the launcher carry theirs as well.

Tempo and metre can change along the song too. The ruler, the grid and everything in time follow them.
