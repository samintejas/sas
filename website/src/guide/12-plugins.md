# Plugins
> Your CLAP instruments and effects, inside the patch.

Signals finds the CLAP plugins installed on your computer and lists them in the browser. A plugin is a module like any other: cable into it, cable out of it, and put it anywhere in the chain. An instrument sits beside samplers and plays the track's notes, with their bends, pressure and slide.

- **Window** opens the plugin's own window.
- Its first seven parameters are knobs on the card. Right-click one to have it turn the parameter you last moved in the window, or any other.
- Those knobs can be automated and moved by signals, as with every other module.
- What you do in a plugin's window can be undone, and is saved with the song.

## A crash stays small

Every plugin runs in a process of its own. If one crashes or hangs, its module goes quiet and says so, and the rest of the song plays on. Click it to start it again as it was.

## What is missing

Signals hosts CLAP plugins only, not VST or Audio Units. Plugins can't take a side chain yet, and only their first stereo output is heard. On Linux, plugin windows need X11 or XWayland.
