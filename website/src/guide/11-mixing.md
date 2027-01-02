# Mixing
> Levels, space, and room for everything.

Press **3** for the mixer. Every track, group and return has a strip with its sends, a pan, a fader, meters, mute and solo.

![The mixer of the demo song](mixer)

## Groups, returns and VCAs

**Groups** mix several tracks into one strip with effects of its own. Fold a group and its tracks are out of the way in the mixer and the timeline alike.

**Returns** are for shared effects, such as one reverb for the whole song. Right-click a send to take it before or after the fader, or to automate it.

**VCAs** are faders with no sound of their own. They move the level of every track you put on them and leave the tracks' own faders where they were.

## Meters

Each meter shows peak and average level, with a line that holds the highest and a light that stays on if it clipped. The master shows loudness as streaming services measure it, in LUFS: momentary, short-term and for the whole song, and the true peak.

## Make room

Put the bass and the drums in one [spectrum](#guide-signals). Where they fight, it glows red and names the track in the way.

![One spectrum with the sub bass, the kick and the kit](compare)

Then lay the [parametric EQ](#module-parametric_eq) over it and drag until it is gone.

## Everything stays in time

Some effects need to look ahead, and some plugins are late. Signals delays the other paths to match, automation and recordings included, and shows the total in the settings.

## When it gets heavy

**Ctrl+Shift+F** freezes a track. It is rendered to audio and sounds the same, while its fader, pan, sends and their automation stay live. The patch is kept, and the same key brings it back.
