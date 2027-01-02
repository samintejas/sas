# Make a sound
> Start from a ready-made one, from a recording, or from nothing.

## From the browser

There are 41 ready-made [sounds](#sounds), each an instrument with its effects. Pick one and it plays on your track at once. None of them is a sealed box: open the patch and every part can be changed.

## From nothing

A simple synth voice is five modules:

1. An oscillator, such as a [vco](#module-vco), with the piano roll's **pitch** cabled in.
2. A [filter](#module-filter) after it.
3. An [adsr](#module-adsr) with the **gate** cabled in.
4. A [vca](#module-vca), with the sound in and the envelope in its cv.
5. A [voice out](#module-voice_out), which says how many notes can ring at once.

Every note gets its own copy of all of it. Now cable the envelope into the filter's cutoff as well, and it opens and closes with each note.

Swap the oscillator and it is another instrument. [Wavetable](#module-wavetable) sweeps through shapes, [unison](#module-unison) stacks up to sixteen voices, [fm op](#module-fm_op) makes bells and growls, [string](#module-string) is plucked, and [granular](#module-granular) turns any recording into a cloud.

![Wavetable, tape, granular and convolution, each drawing its own sound](colours)

## The guitar

The [guitar](#module-guitar) has no recordings in it. Strings are modelled, and so is the player: a pick or a thumb, a palm that mutes, a hand that hammers, slides and bends. It can be electric, steel string, nylon string or bass.

![The guitar with its strings and pick, cabled into an amp and a delay](guitar)

- **Play: lead** puts overlapping notes on one string, so they are joined the way a guitarist joins them.
- Draw a **bend** on a note and the string is pushed. **Pressure** adds vibrato, and **slide** rests the palm on the strings.
- Cable it into the [amp](#module-amp) for everything from glassy clean to a singing lead.

## Play a recording

Drop a sound on a [sampler](#module-sampler) and it plays across the keys. Click its waveform to set where notes start and where the loop comes back to.

For a whole instrument use the [multisampler](#module-multi_sampler). It opens SFZ files, and if you drop a folder of recordings on it, it reads the note, the strength and the take from their names. Each recording has its own keys, strength, tuning, gain and side.

![The grand piano with its 120 recordings laid out over the keys](piano)

Recordings in the same choke group cut each other off, as a closed hi-hat does an open one.

## The instruments that come with it

Recorded note by note and free to use in your music: a grand piano, an upright piano, a frozen piano, a string section, short cellos, a string haze, a french horn, a harp, a zither, a marimba, a glockenspiel, a flute, an erhu, a classical guitar, an electric bass and a drum kit. The people who made the recordings are in the [credits](#credits).

## Drums

Use the [drum rack](#module-drum_rack) for synthesised drums, one to each note. Or put a [note split](#module-note_split) behind a euclid and give every drum a sampler and effects of its own.

## Layer sounds

A track can hold several instruments. Cable the same notes into two of them for a layer, or split the keyboard so the left hand plays a bass and the right hand a pad.
