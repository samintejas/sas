# The patch
> Every track is one open canvas, from the first note to the last effect.

Notes come in on the left, instruments turn them into sound, and effects shape it on the way out. All of it sits on the same canvas. Colour tells you what a module does: amber makes or changes notes, blue makes sound, green changes sound.

![A bass patch from the demo song, from the piano roll to the voice out](whole)

## Cables

Drag from an output to an input. A solid blue cable carries sound. A dashed violet cable carries a signal: a pitch, a gate, an envelope, a slow wave.

The colour is only there to help you read. Sound and signals run at the same rate, so either goes into the other. Cable an oscillator into a filter's cutoff, or let a drum loop open a gate.

- Drag a cable off an input to unplug it or move it somewhere else.
- One output can go to as many places as you like.
- When a second sound goes into the same audio input, a [mix](#module-merge) appears in front of it, so you can always see and set how loud each one is.
- A cable can go backwards. Feed an effect back into the synth it came from and it goes round one sample later, or 64 samples later when it crosses from the effects to the instrument.

## Notes are signals too

A piano roll doesn't send "notes" into a black box. It has three outputs: **pitch**, **gate** and **vel**. The gate is high while a note is held, and as high as the note is strong. One cable carries every note of a chord, with a voice to each.

That means you can do anything to them. Send the gate to an envelope and the pitch to two oscillators. Send only the gate to a drum. Put a [slew](#module-slew) on the pitch for glide. Cable one track's gate to another track through a [send](#module-bus_send) and its rhythm plays there too.

Nothing is assumed: no gate means silence, and no pitch means one fixed note.

## Move a knob with a signal

Drop a cable on a knob, or right-click it and choose **modulation…**. The knob gets a ring that shows how far it moves and a dot that shows where it is now.

The card that opens lists everything that moves the knob. Each has an amount, and can itself be scaled by something else, such as how hard you play. Right-click a source instead and you see every knob it moves. Press **map** on an envelope or an LFO, and then drag any knob to set how far it goes.

This works for choices and for note modules as well. An LFO on the number of hits in a [euclid](#module-euclid) keeps the rhythm changing.

## Keep it tidy

- The tidy icon at the bottom right sets the modules out in the order the signal runs.
- **F** shows the whole patch, or goes back to full size.
- Pick several modules and press **Ctrl+G** to fold them into one card. The knobs and ports you choose stay on its face.
- Save a group, or the whole patch, as a preset and it appears in the browser for any other track.

## Macros

Each track has sixteen macros in the [panel](#guide-signals). One macro can move several knobs at once, each over its own range. Press **map**, touch a knob, and the next free macro has it. Macros can be automated and played from a controller.

## Only where you want it

Press the rows icon on an effect, an LFO or a note module and it gets a row of its own under its track on the timeline. It then works only inside the [blocks](#guide-arrange) you draw there.
