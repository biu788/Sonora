use super::{Mixer, playback};
use sonora::{Change, Id, State, WAITING};
use std::{
    collections::VecDeque,
    f32::consts::TAU,
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cue {
    MicOn,
    MicOff,
    Deaf,
    Undeaf,
    Join,
    Leave,
    PrivateMessage,
}

// Decide from the pre-change state, but play only once the delta is accepted.
pub(crate) fn change_cue(
    state: &State,
    me: Id,
    current: Id,
    change: &Change,
    deaf: bool,
) -> Option<Cue> {
    match *change {
        Change::RoomDeleted(id) if id == current && current != WAITING => Some(Cue::Leave),
        Change::Moved { id, room, .. } if id == me && current != room => Some(if room == WAITING {
            Cue::Leave
        } else {
            Cue::Join
        }),
        _ if deaf || current == WAITING => None,
        Change::Moved { id, room, .. } => {
            let previous = state.user(id)?.room;
            if previous == room {
                None
            } else if room == current {
                Some(Cue::Join)
            } else if previous == current {
                Some(Cue::Leave)
            } else {
                None
            }
        }
        Change::Left(id) if id != me && state.user(id)?.room == current => Some(Cue::Leave),
        _ => None,
    }
}

impl Cue {
    // A single soft tap. The pitch settles quickly while the overtone fades.
    fn soft_tap(rate: u32, start: f32, end: f32) -> VecDeque<f32> {
        let len = rate * 108 / 1000;
        (0..len)
            .map(|i| {
                let t = i as f32 / rate as f32;
                let glide = (-t / 0.019).exp();
                let phase = TAU * (end * t + (start - end) * 0.019 * (1. - glide));
                let attack = (t / 0.004).min(1.);
                let envelope = attack * attack * (3. - 2. * attack) * (1. - t / 0.108).powi(2);
                let body = phase.sin() + 0.11 * glide * (2.6 * phase).sin();
                0.115 * envelope * body
            })
            .collect()
    }

    fn samples(self, rate: u32) -> VecDeque<f32> {
        // Offset, duration (ms) and frequency (Hz). Short, rounded attacks
        // and a fading second harmonic keep the cues distinct from speech.
        let notes: &[(usize, usize, f32)] = match self {
            Self::MicOn => &[(0, 100, 392.), (65, 110, 523.), (130, 124, 659.)],
            Self::MicOff => &[(0, 100, 523.), (65, 110, 392.), (130, 124, 330.)],
            Self::Deaf => return Self::soft_tap(rate, 494., 294.),
            Self::Undeaf => return Self::soft_tap(rate, 330., 554.),
            Self::Join => &[(0, 154, 523.), (90, 180, 784.)],
            Self::Leave => &[(0, 154, 659.), (90, 180, 440.)],
            Self::PrivateMessage => &[(0, 82, 880.), (66, 148, 1175.)],
        };
        let frames = |ms: usize| rate as usize * ms / 1000;
        let mut samples = VecDeque::new();
        for &(offset, duration, pitch) in notes {
            let start = frames(offset);
            let len = frames(duration);
            samples.resize(start + len, 0.);
            for i in 0..len {
                let phase = TAU * pitch * i as f32 / rate as f32;
                let attack = (i as f32 / frames(6) as f32).min(1.);
                let decay = 1. - i as f32 / len as f32;
                let tone = phase.sin() + 0.14 * decay * (2. * phase).sin();
                samples[start + i] += 0.135 * attack * decay * decay * tone;
            }
        }
        samples
    }
}

pub(crate) struct Player {
    tx: SyncSender<(Cue, String)>,
    pub errors: Receiver<String>,
}

impl Player {
    pub(crate) fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel::<(Cue, String)>(8);
        let (ui, errors) = mpsc::channel();
        // Separate from voice capture so tones work offline and finish even
        // after leaving a channel. Release the output stream between bursts.
        std::thread::spawn(move || {
            let mut output = None;
            loop {
                let (cue, name) = match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(request) => request,
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {
                        output = None;
                        let Ok(request) = rx.recv() else { break };
                        request
                    }
                };
                if output.as_ref().is_none_or(|(device, _, _)| device != &name) {
                    let mix = Mixer::default();
                    let stream = playback(mix.clone(), ui.clone(), &name).or_else(|e| {
                        if !name.is_empty()
                            && super::probe(false, &name) == super::DeviceStatus::Missing
                        {
                            playback(mix.clone(), ui.clone(), "")
                        } else {
                            Err(e)
                        }
                    });
                    match stream {
                        Ok(stream) => output = Some((name, stream, mix)),
                        Err(e) => {
                            let _ = ui.send(format!("提示音播放失败：{e}"));
                            continue;
                        }
                    }
                }
                let (_, (_, rate), mix) = output.as_ref().unwrap();
                let samples = cue.samples(*rate);
                // Bound simultaneous sounds even during a burst of joins.
                mix.lock().unwrap().insert(cue as Id, samples);
            }
        });
        Self { tx, errors }
    }

    pub(crate) fn play(&self, cue: Cue, output: &str) {
        let _ = self.tx.try_send((cue, output.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sonora::User;

    fn moved(id: Id, room: Id) -> Change {
        Change::Moved {
            id,
            room,
            bitrate: if room == WAITING {
                0
            } else {
                sonora::DEFAULT_BITRATE
            },
        }
    }

    fn hear(state: &State, me: Id, change: &Change, deaf: bool) -> Option<Cue> {
        change_cue(state, me, state.user(me)?.room, change, deaf)
    }

    fn members(rooms: &[Id]) -> State {
        let users = rooms
            .iter()
            .enumerate()
            .map(|(i, &room)| User {
                avatar: None,
                id: i as Id + 1,
                room,
                name: i.to_string(),
                identity: i.to_string(),
                ip: None,
                muted: false,
                deaf: false,
                admin: false,
            })
            .collect();
        State {
            users,
            ..Default::default()
        }
    }

    #[test]
    fn switching_channels_notifies_each_side_once() {
        let before = members(&[1, 1, 2, 3, WAITING]);
        let change = moved(1, 2);
        for (me, expected) in [
            (1, Some(Cue::Join)),
            (2, Some(Cue::Leave)),
            (3, Some(Cue::Join)),
            (4, None),
            (5, None),
        ] {
            assert_eq!(hear(&before, me, &change, false), expected);
        }
        assert_eq!(hear(&before, 2, &change, true), None);
        assert_eq!(hear(&before, 3, &change, true), None);
        assert_eq!(hear(&before, 1, &change, true), Some(Cue::Join));
    }

    #[test]
    fn only_confirmed_membership_changes_play() {
        let lobby = members(&[1, WAITING]);
        let joined = members(&[1, 1]);
        for me in [1, 2] {
            assert_eq!(hear(&lobby, me, &moved(2, 1), false), Some(Cue::Join));
            assert_eq!(
                hear(&joined, me, &moved(2, WAITING), false),
                Some(Cue::Leave)
            );
        }
        assert_eq!(hear(&joined, 1, &Change::Left(2), false), Some(Cue::Leave));
        assert_eq!(hear(&lobby, 1, &Change::Left(2), false), None);
        assert_eq!(
            hear(&joined, 1, &Change::RoomDeleted(1), true),
            Some(Cue::Leave)
        );
        assert_eq!(hear(&joined, 1, &Change::RoomDeleted(2), false), None);
        assert_eq!(hear(&joined, 1, &moved(2, 1), false), None);
        assert_eq!(
            hear(
                &joined,
                1,
                &Change::Status {
                    id: 2,
                    muted: true,
                    deaf: true
                },
                false
            ),
            None
        );
        assert_eq!(hear(&joined, 2, &moved(2, 1), false), None);
    }

    #[test]
    fn cues_are_distinct_and_fade_at_device_rate() {
        for rate in [44100, 48000, 96000] {
            let mut sounds = Vec::new();
            for cue in [
                Cue::MicOn,
                Cue::MicOff,
                Cue::Deaf,
                Cue::Undeaf,
                Cue::Join,
                Cue::Leave,
                Cue::PrivateMessage,
            ] {
                let sound = cue.samples(rate);
                let duration = sound.len() as f32 / rate as f32;
                if matches!(cue, Cue::Deaf | Cue::Undeaf) {
                    assert!((0.10..0.12).contains(&duration));
                } else {
                    assert!((0.13..0.28).contains(&duration));
                }
                assert!(sound.iter().all(|s| s.abs() < 0.25));
                assert!(sound.iter().any(|s| s.abs() > 0.09));
                assert_eq!(sound[0], 0.);
                assert!(sound.back().unwrap().abs() < 0.0001);
                assert!(!sounds.contains(&sound));
                sounds.push(sound);
            }
        }
    }

    #[test]
    #[ignore = "requires an audio output device"]
    fn output_consumes_a_silent_cue() {
        let (tx, rx) = mpsc::channel();
        let mix = Mixer::default();
        let (_stream, rate) = playback(mix.clone(), tx, "").unwrap();
        let mut samples = Cue::Join.samples(rate);
        samples.make_contiguous().fill(0.);
        mix.lock().unwrap().insert(0, samples);
        for _ in 0..100 {
            assert!(rx.try_recv().is_err());
            if mix.lock().unwrap().is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("Audio device did not consume the cue");
    }
}
