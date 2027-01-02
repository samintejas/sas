# Built-in spaces

Impulse responses for the convolution reverb.

Three are recordings their makers put in the public domain on
[OpenAIR](https://www.openairlib.net), taken from the copies in
[Reverb.js](https://github.com/andigamesandmusic/Reverb.js) (`Library/`, each with
its source and licence beside it). They were cut to where the recording's own noise
takes over, faded out and saved as 16 bit.

| File | Recording | Licence |
|---|---|---|
| `bedroom.wav` | Empty Apartment Bedroom, a handclap on a Zoom H4n | public domain |
| `tunnel.wav` | Railroad Tunnel (Purnode's Tunnel), 80 m long | public domain |
| `church.wav` | Saint Lawrence Church, Molenbeek-Wersbeek, Belgium, a sine sweep with two DPA 4060 | public domain |

Hall, cathedral, plate and spring are not recordings: `src/spaces.rs` works them out.

Only add recordings that are in the public domain (or CC0). Anything that asks for
credit or for the same licence would pass that on to the songs made with it.
