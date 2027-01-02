# Files and safety
> What gets saved, what comes out, and what happens when something goes wrong.

## Your work is looked after

Signals saves a backup every two minutes and keeps the last ten. If it or your computer crashes, it offers your unsaved work when you next open it, even for a song you never saved.

If your audio device disappears, playback stops where it is and starts looking for it. If a track's sound runs away, as feedback can, that track alone is silenced and named, and the others play on.

## Get music out

| In the file menu | What you get |
|---|---|
| export song as wav | the whole song, until the last echo has gone |
| export loop as wav | only the loop |
| export stems | a file for each group, track and return, all the same length |
| export every track | a file for every single track |
| export midi | the notes as a MIDI file, with what the generators played |

Exports are 32-bit WAV files and run in the background while you go on working. What you export is what you heard.

## Get music in

Drop a file on the window. Audio lands on the timeline, a MIDI file gets a track for each channel, and a `.signals` folder opens as a project.

| Opens | Doesn't open yet |
|---|---|
| WAV, FLAC, AIFF, Ogg Vorbis | MP3 |
| SFZ instruments | SF2, Kontakt, Decent Sampler |
| MIDI files | |

## Crackles and dropouts

Open settings › audio and choose a bigger **audio buffer**. 1024 frames is where it starts; 2048 is safer on a slow computer, and 256 feels quicker under your fingers. The page also counts dropouts and shows how hard the engine is working.

![The audio settings](set)

Signals uses your system's default speakers and microphone. To use another audio interface, make it the default in your system's sound settings before you open Signals.
