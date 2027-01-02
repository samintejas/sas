//! sat's native UI.
//!
//! Views draw the document into a vello scene; text is laid out with parley
//! in the bundled Geist fonts; colours and sizes come from the Dots tokens in
//! `sat-theme`. The same scene renders to a window or, for tests and
//! screenshots, to an offscreen image.

#![warn(missing_docs)]

pub mod area;
pub mod arrange;
pub mod arrange_edit;
pub mod audio_edit;
pub mod automation;
pub mod blockrow;
pub mod browser;
pub mod chords;
pub mod clip_card;
pub mod context;
pub mod controls;
pub mod demo;
pub mod demo_sounds;
pub mod display;
pub mod dock;
pub mod face;
pub mod fixture;
pub mod gfx;
pub mod homes;
pub mod icons;
pub mod import;
pub mod join;
pub mod keymap;
pub mod launch_inspector;
pub mod launch_record;
pub mod links;
pub mod midi_record;
pub mod mixer;
pub mod mod_inspector;
pub mod note_curves;
pub mod paint;
pub mod palette;
pub mod panel;
pub mod patch;
pub mod piano_roll;
pub mod pop;
pub mod quantize;
pub mod quick;
pub mod randomize;
pub mod record;
pub mod roll_edit;
pub mod session;
pub mod setting;
pub mod settings;
pub mod shell;
pub mod showcase;
pub mod showcase_sounds;
pub mod signals;
pub mod slice;
pub mod song;
pub mod starter;
pub mod steps;
pub mod time_zoom;
pub mod tracks;
pub mod visual;
