# Notes
> Write them, play them in, or build something that writes them for you.

Every region has its own notes, and a track can have several things making them at once: a piano roll for the melody, a euclid for the rhythm, a turing for the part that never repeats.

## The piano roll

Click to draw a note and keep dragging for its length. Drag notes to move them, drag their right edge to resize them. **B** switches between drawing and selecting, **Q** quantizes, and **Ctrl+D** duplicates right behind.

Under the notes is a lane for velocity, pan, gain, bend, pressure or slide. Bend, pressure and slide draw a curve across each note, so a note can move while it sounds.

![The piano roll with a bend drawn across some of the notes](roll)

**Let it vary.** The dice button opens the randomize page. On **every play** you give notes a range and a chance, and they are rolled fresh each time round. On **now** you scatter velocity, timing, length and pitch once.

![The randomize page beside the notes](rand)

**Keep in key.** Give the roll a scale and its keyboard shows which notes belong. Fold hides the rest. It never changes what you wrote.

## Euclid: rhythm from a circle

Pick how many **steps** go round and how many **hits** to spread over them. Three hits in eight steps is a tresillo; five in eight is a cinquillo. Turn the ring to start somewhere else.

![Two rings of hits with the steps of the picked ring beside them](euclid)

Add a ring for each drum. Rings can have different lengths, so they drift against each other. Click a step to force it on or off, and give any step its own velocity, chance, nudge, flam or ratchet. Each ring also has its own gate output, so the kick can be cabled to one sampler and the hat to another.

## Turing: a phrase that wanders

Set how many steps it has and how likely each one is to **change** as it comes round. At 0% the phrase is locked. Turn it up and it drifts away from where it began. It always stays in the scale and range you give it.

![The turing editor: each step stands as high as its pitch](turing)

## Chord builder: progressions in key

The circle of fifths lights the chords that fit, and marks the best ones to go to next. The pads hold the key's triads, sevenths and ninths, and the chords you can borrow from its parallel key. Click them in, or start from one of sixteen common progressions.

![The chord builder: a circle of fifths, pads of chords, and a progression](chords)

Choose how the chords are spread, whether each moves as little as possible from the last, and a rhythm: held, pulsed, off the beat or as an arpeggio. Hold a pad, or press **1** to **7**, to play a chord live.

## Change notes on the way

Put these between the note maker and the instrument: [arp](#module-arp), [chord](#module-chord), [scale](#module-scale), [groove](#module-groove), [transpose](#module-transpose), [velocity](#module-velocity), [chance](#module-chance). Your written notes stay as they are; only what is heard changes.

## Scale and groove

The song has one scale and one groove, shown in the top bar. Each module that uses one can follow the song, follow a setting you saved by name, or have its own.

A groove is sixteen steps, each a little late or early and a little loud or soft. Pick an MPC or swing groove, or take the feel from a region that already has it.

## Keep what you like

When a generator plays something you love, press **copy to piano roll**. What it played becomes ordinary notes in this region, and it plays on in the others. Or press the **dice** on the region to hold the last thing you heard, so it plays the same every time.

## Play it in

Plug in a MIDI keyboard and it works. Arm a track and press **R** to record. MPE controllers record bend, pressure and slide for every finger.
