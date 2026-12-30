pub(super) mod cues;

use super::net::Update;
use anyhow::{Context, Result};
use bytes::Buf;
use cpal::{
    FromSample, Sample, SampleFormat, SizedSample, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use serde::{Deserialize, Serialize};
use sonora::Id;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    time::{Duration, Instant},
};

#[derive(Copy, Clone, Serialize, Deserialize, PartialEq, Default)]
pub(super) enum Mode {
    #[default]
    Push,
    Auto,
    Open,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sound {
    pub mode: Mode,
    pub binding: i32,
    pub input: String,
    pub output: String,
    pub threshold: i32,
}
impl Default for Sound {
    fn default() -> Self {
        Self {
            mode: Mode::Push,
            binding: 0x56,
            input: String::new(),
            output: String::new(),
            threshold: -40,
        }
    }
}
impl Sound {
    pub(super) fn reset_missing_devices(&mut self, status: &[DeviceStatus; 2]) -> bool {
        let mut changed = false;
        for (name, device) in [&mut self.input, &mut self.output].into_iter().zip(status) {
            if *device == DeviceStatus::Missing && !name.is_empty() {
                name.clear();
                changed = true;
            }
        }
        changed
    }

    pub(super) fn key_name(&self) -> String {
        super::native::key_name(self.binding)
    }
    pub(super) fn description(&self) -> String {
        match self.mode {
            Mode::Push if crate::i18n::english() => format!("Hold {}", self.key_name()),
            Mode::Auto if crate::i18n::english() => "Voice activation".into(),
            Mode::Open if crate::i18n::english() => "Open mic".into(),
            Mode::Push => format!("按住 {} 说话", self.key_name()),
            Mode::Auto => "语音激活".into(),
            Mode::Open => "持续发言".into(),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MemberVolume {
    level: u16,
    blocked: bool,
}
impl Default for MemberVolume {
    fn default() -> Self {
        Self {
            level: 100,
            blocked: false,
        }
    }
}
impl MemberVolume {
    pub(super) const MAX: u16 = 500;
    pub(super) fn valid(&self) -> bool {
        (1..=Self::MAX).contains(&self.level)
    }

    pub(super) fn percent(self) -> u16 {
        if self.blocked { 0 } else { self.level }
    }
    pub(super) fn set(&mut self, percent: u16) {
        self.blocked = percent == 0;
        if !self.blocked {
            self.level = percent.min(Self::MAX);
        }
    }
    pub(super) fn toggle_block(&mut self) {
        self.blocked = !self.blocked;
    }
}

#[derive(Default, Clone)]
pub(super) struct Controls {
    pub sound: Sound,
    pub muted: bool,
    pub deaf: bool,
    pub testing: bool,
    pub binding: bool,
    pub typing: bool,
    pub bitrate: u16,
    pub room: Id,
    pub playback: Arc<Mutex<Playback>>,
    pub device_errors: [Option<Arc<str>>; 2],
    pub reopen_devices: bool,
    pub level: i32,
    pub capture_epoch: u64,
    pub changed_at: Option<Instant>,
}

impl Controls {
    // Record transitions at the source, including mute/unmute and A -> B -> A
    // that happen entirely between two audio worker iterations.
    fn invalidate_capture(&mut self) {
        self.capture_epoch = self.capture_epoch.wrapping_add(1);
        self.changed_at = Some(Instant::now());
    }

    pub(super) fn set_status(&mut self, muted: bool, deaf: bool) {
        if (self.muted, self.deaf) != (muted, deaf) {
            (self.muted, self.deaf) = (muted, deaf);
            self.invalidate_capture();
        }
    }

    pub(super) fn set_testing(&mut self, testing: bool) {
        if self.testing != testing {
            self.testing = testing;
            self.invalidate_capture();
        }
    }

    pub(super) fn set_binding(&mut self, binding: bool) {
        if self.binding != binding {
            self.binding = binding;
            self.invalidate_capture();
        }
    }

    pub(super) fn set_typing(&mut self, typing: bool) {
        if self.sound.mode == Mode::Push && self.typing != typing {
            self.invalidate_capture();
        }
        self.typing = typing;
    }

    pub(super) fn set_sound(&mut self, sound: &Sound) {
        if self.sound != *sound {
            self.sound.clone_from(sound);
            self.invalidate_capture();
        }
    }

    pub(super) fn set_threshold(&mut self, threshold: i32) {
        if self.sound.threshold != threshold {
            self.sound.threshold = threshold;
            self.invalidate_capture();
        }
    }

    pub(super) fn set_channel(&mut self, room: Id, bitrate: u16) {
        if self.room != room {
            self.room = room;
            self.invalidate_capture();
        }
        self.bitrate = bitrate;
    }

    fn reset_playback_for(&self, next: &Self) -> bool {
        self.room != next.room
            || self.testing != next.testing
            || (!self.deaf && next.deaf && !next.testing)
    }

    fn can_transmit(&self) -> bool {
        self.room != 0
            && !self.muted
            && !self.deaf
            && !self.testing
            && !self.binding
            && !(self.sound.mode == Mode::Push && self.typing)
    }
}

#[derive(Default)]
struct PushToTalk {
    wait_for_release: bool,
}
impl PushToTalk {
    fn active(&mut self, typing: bool, held: bool) -> bool {
        // A key used to type must not open the mic if focus moves before key-up.
        self.wait_for_release = held && (typing || self.wait_for_release);
        held && !self.wait_for_release
    }
}
const N: usize = 960;
const RATE: u32 = 48000;
// Apply only to incoming speech. The microphone monitor shares the mixer.
const VOICE_PLAYBACK_GAIN: f32 = 2.;
type Frame = [f32; N];
type Mixer = Arc<Mutex<HashMap<Id, VecDeque<f32>>>>;

// The output callback only touches mix. Volume edits and decoder enqueues
// serialize separately from capture, so an in-flight decode cannot refill a
// queue after it has been silenced.
#[derive(Default)]
pub(super) struct Playback {
    mix: Mixer,
    volumes: HashMap<Id, MemberVolume>,
    resume_after: HashMap<Id, Instant>,
    activity: HashMap<Id, (Id, Instant)>,
    listening: bool,
    listen_dirty: bool,
}

impl Playback {
    pub(super) fn volume(&self, id: Id) -> MemberVolume {
        self.volumes.get(&id).copied().unwrap_or_default()
    }
    pub(super) fn change_volume(
        &mut self,
        id: Id,
        edit: impl FnOnce(&mut MemberVolume),
    ) -> Option<MemberVolume> {
        let prior = self.volume(id);
        let mut volume = prior;
        edit(&mut volume);
        if prior == volume {
            return None;
        }
        let silent = prior.percent() == 0;
        if volume == MemberVolume::default() {
            self.volumes.remove(&id);
        } else {
            self.volumes.insert(id, volume);
        }
        if volume.percent() == 0 {
            self.mix.lock().unwrap().remove(&id);
        } else if silent {
            self.resume_after.insert(id, Instant::now());
        }
        self.listen_dirty |= silent != (volume.percent() == 0);
        Some(volume)
    }
    fn listen(&mut self, enabled: bool) {
        self.listen_dirty |= self.listening != enabled;
        self.listening = enabled;
    }
    pub(super) fn blocked_ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.volumes
            .iter()
            .filter_map(|(&id, v)| v.blocked.then_some(id))
    }
    pub(super) fn sync_listening(&mut self, commands: &tokio::sync::mpsc::Sender<sonora::Command>) {
        if !self.listen_dirty {
            return;
        }
        let blocked = self.blocked_ids().collect();
        self.listen_dirty = commands
            .try_send(sonora::Command::Listen {
                enabled: self.listening,
                blocked,
            })
            .is_err();
    }
    pub(super) fn forget(&mut self, id: Id) {
        self.volumes.remove(&id);
        self.resume_after.remove(&id);
        self.mix.lock().unwrap().remove(&id);
        self.activity.remove(&id);
    }
    fn gain_for(&self, packet: &QueuedVoice, peers: &mut HashMap<Id, Speaker>) -> Option<f32> {
        let id = packet.id;
        let percent = self.volume(id).percent();
        if percent == 0 {
            peers.remove(&id);
            return None;
        }
        if let Some(&since) = self.resume_after.get(&id) {
            if peers.get(&id).is_some_and(|p| p.time <= since) {
                peers.remove(&id);
            }
            if packet.received <= since {
                return None;
            }
        }
        Some(VOICE_PLAYBACK_GAIN * (percent as f32 / 100.))
    }
    pub(super) fn talking(&mut self, id: Id, room: Id, at: Instant) {
        if let Some(last) = self.activity.get_mut(&id) {
            // Activity is coalesced until the UI drains the latest timestamp.
            if last.1 < at {
                *last = (room, at);
            }
        } else if self.activity.len() < 256 {
            self.activity.insert(id, (room, at));
        }
    }
    pub(super) fn drain_activity(&mut self) -> impl Iterator<Item = (Id, (Id, Instant))> + '_ {
        self.activity.drain()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CaptureStamp {
    epoch: u64,
    room: Id,
    allowed: bool,
}
impl CaptureStamp {
    fn at(s: &Controls, now: Instant, buffer_age: Duration, pressed: bool) -> Option<Self> {
        // A driver buffer delivered after a switch may still contain old samples.
        if s.changed_at
            .is_some_and(|at| now.saturating_duration_since(at) < buffer_age)
        {
            return None;
        }
        Some(Self {
            epoch: s.capture_epoch,
            room: s.room,
            allowed: s.can_transmit() && pressed,
        })
    }
    fn matches(self, s: &Controls) -> bool {
        self.epoch == s.capture_epoch && self.room == s.room
    }
    fn may_send(self, s: &Controls) -> bool {
        self.allowed
            && self.matches(s)
            && s.can_transmit()
            && (s.sound.mode != Mode::Push || held(s.sound.binding))
    }
}
struct Captured {
    samples: Frame,
    stamp: CaptureStamp,
}

fn devices(input: bool) -> Result<impl Iterator<Item = (String, cpal::Device)>> {
    let host = cpal::default_host();
    let list = if input {
        host.input_devices()?
    } else {
        host.output_devices()?
    };
    let mut counts = HashMap::new();
    Ok(list.filter_map(move |dev| {
        let mut name = dev.name().ok()?;
        let count = counts.entry(name.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            name.push_str(&format!(" ({count})"))
        }
        Some((name, dev))
    }))
}
pub(super) fn names(input: bool) -> Vec<String> {
    std::iter::once(String::new())
        .chain(devices(input).into_iter().flatten().map(|d| d.0))
        .collect()
}
#[derive(PartialEq)]
pub(super) enum DeviceStatus {
    Default(Option<String>),
    Selected,
    Missing,
}
pub(super) fn probe(input: bool, name: &str) -> DeviceStatus {
    if name.is_empty() {
        return DeviceStatus::Default(device(input, "").ok().and_then(|d| d.name().ok()));
    }
    // A failed enumeration is not evidence that the selected mic disappeared.
    if devices(input).is_ok_and(|mut list| !list.any(|(n, _)| n == name)) {
        DeviceStatus::Missing
    } else {
        DeviceStatus::Selected
    }
}
impl DeviceStatus {
    pub(super) fn default_changed(&self, prior: &Self) -> bool {
        matches!((self, prior), (Self::Default(a), Self::Default(b)) if a != b)
    }
}
fn device(input: bool, name: &str) -> Result<cpal::Device> {
    if name.is_empty() {
        let host = cpal::default_host();
        return if input {
            host.default_input_device().context("未找到麦克风")
        } else {
            host.default_output_device().context("未找到播放设备")
        };
    }
    devices(input)?
        .find(|(n, _)| n == name)
        .map(|(_, d)| d)
        .context("所选设备已断开")
}
fn resample_input(
    samples: impl Iterator<Item = f32>,
    rate: u32,
    phase: &mut u32,
    prev: &mut f32,
    mut emit: impl FnMut(f32),
) {
    if rate == RATE {
        samples.for_each(emit);
        return;
    }
    for x in samples {
        *phase += RATE;
        while *phase >= rate {
            *phase -= rate;
            emit(x + (*prev - x) * (*phase as f32 / RATE as f32));
        }
        *prev = x;
    }
}

fn capture(
    tx: SyncSender<Captured>,
    controls: Arc<Mutex<Controls>>,
    errors: Sender<String>,
    name: &str,
) -> Result<Stream> {
    let dev = device(true, name)?;
    let cfg = dev.default_input_config()?;
    let channels = cfg.channels() as usize;
    let rate = cfg.sample_rate().0;
    let mut frame = [0.; N];
    let (mut pos, mut phase, mut prev) = (0, 0, 0.);
    let mut previous = None;
    let mut push = PushToTalk::default();
    let error = move |e| {
        let _ = errors.send(format!("录音设备异常：{e}"));
    };
    macro_rules! build {
        ($t:ty) => {
            dev.build_input_stream(
                &cfg.config(),
                move |buf: &[$t], info| {
                    let now = Instant::now();
                    let Ok(s) = controls.try_lock() else {
                        previous = None;
                        return;
                    };
                    let pressed =
                        s.sound.mode != Mode::Push || push.active(s.typing, held(s.sound.binding));
                    let ts = info.timestamp();
                    let age = ts
                        .callback
                        .duration_since(&ts.capture)
                        .unwrap_or_default()
                        .max(Duration::from_secs_f64(
                            (buf.len() / channels) as f64 / rate as f64,
                        ));
                    let Some(stamp) = CaptureStamp::at(&s, now, age, pressed) else {
                        previous = None;
                        return;
                    };
                    drop(s);
                    if previous != Some(stamp) {
                        (pos, phase, prev) = (0, 0, 0.);
                        previous = Some(stamp);
                    }
                    let mono = buf.chunks_exact(channels).map(|f| {
                        f.iter().map(|x| f32::from_sample(*x)).sum::<f32>() / channels as f32
                    });
                    resample_input(mono, rate, &mut phase, &mut prev, |sample| {
                        frame[pos] = sample;
                        pos += 1;
                        if pos == N {
                            let _ = tx.try_send(Captured {
                                samples: frame,
                                stamp,
                            });
                            pos = 0;
                        }
                    });
                },
                error,
                None,
            )?
        };
    }
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => build!(f32),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I32 => build!(i32),
        SampleFormat::U16 => build!(u16),
        _ => anyhow::bail!("不支持的录音格式"),
    };
    stream.play()?;
    Ok(stream)
}
fn playback(mix: Mixer, ui: Sender<String>, name: &str) -> Result<(Stream, u32)> {
    let dev = device(false, name)?;
    let cfg = dev.default_output_config()?;
    let rate = cfg.sample_rate().0;
    let config = cfg.config();
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => output::<f32>(&dev, &config, mix, ui)?,
        SampleFormat::I16 => output::<i16>(&dev, &config, mix, ui)?,
        SampleFormat::I32 => output::<i32>(&dev, &config, mix, ui)?,
        SampleFormat::U16 => output::<u16>(&dev, &config, mix, ui)?,
        _ => anyhow::bail!("不支持的播放格式"),
    };
    stream.play()?;
    Ok((stream, rate))
}
fn output<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    mix: Mixer,
    ui: Sender<String>,
) -> Result<Stream> {
    let channels = cfg.channels as usize;
    Ok(dev.build_output_stream(
        cfg,
        move |out: &mut [T], _| mix_output(out, channels, &mix),
        move |e| {
            let _ = ui.send(format!("播放设备异常：{e}"));
        },
        None,
    )?)
}
fn mix_output<T: SizedSample + FromSample<f32>>(out: &mut [T], channels: usize, mix: &Mixer) {
    if let Ok(mut active) = mix.try_lock()
        && !active.is_empty()
    {
        // Visit each queue once per block. Sum in the same order as before and
        // clamp only after all speakers have contributed to a sample.
        const BLOCK: usize = 512;
        for block in out.chunks_mut(BLOCK * channels) {
            // Match f32::sum's identity, including the tail of a drained queue.
            let mut sums = [-0.0f32; BLOCK];
            let frames = block.len() / channels;
            for queue in active.values_mut() {
                let count = frames.min(queue.len());
                let mut dst = &mut sums[..count];
                let (front, back) = queue.as_slices();
                for part in [front, back] {
                    let n = dst.len().min(part.len());
                    for (sum, sample) in dst[..n].iter_mut().zip(&part[..n]) {
                        *sum += sample;
                    }
                    dst = &mut dst[n..];
                }
                queue.drain(..count);
            }
            for (frame, sum) in block.chunks_exact_mut(channels).zip(&sums) {
                frame.fill(T::from_sample(sum.clamp(-1., 1.)));
            }
        }
        active.retain(|_, q| !q.is_empty());
    } else {
        out.fill(T::from_sample(0.));
    }
}

struct Speaker {
    decoder: opus::Decoder,
    last: u32,
    time: Instant,
}

// New speakers cannot expire before the oldest live decoder.
fn expire_decoders(peers: &mut HashMap<Id, Speaker>, now: Instant) -> Instant {
    const IDLE: Duration = Duration::from_secs(8);
    let mut next = now + IDLE;
    peers.retain(|_, p| {
        let expiry = p.time + IDLE;
        if expiry <= now {
            return false;
        }
        next = next.min(expiry);
        true
    });
    next
}

// Parse the header once before queueing for playback. Only hold packets
// after a short gap, and only while playout has enough samples to keep going.
pub(super) struct QueuedVoice {
    id: Id,
    room: Id,
    seq: u32,
    received: Instant,
    payload: bytes::Bytes,
}
impl QueuedVoice {
    pub(super) fn parse(mut data: bytes::Bytes) -> Option<Self> {
        if !(13..=1012).contains(&data.len()) {
            return None;
        }
        Some(Self {
            id: data.get_u32(),
            room: data.get_u32(),
            seq: data.get_u32(),
            received: Instant::now(),
            payload: data,
        })
    }
    fn distance(&self, peers: &HashMap<Id, Speaker>) -> u32 {
        self.seq
            .wrapping_sub(peers.get(&self.id).map_or(0, |p| p.last))
    }
    fn wait(&self, peers: &HashMap<Id, Speaker>, mix: &Mixer, rate: u32, now: Instant) -> bool {
        (2..=3).contains(&self.distance(peers))
            && now.saturating_duration_since(self.received) < Duration::from_millis(10)
            && mix
                .lock()
                .unwrap()
                .get(&self.id)
                .is_some_and(|q| q.len() > rate as usize / 100)
    }
}

fn unpack(
    packet: &QueuedVoice,
    s: &Controls,
    rate: u32,
    peers: &mut HashMap<Id, Speaker>,
    mix: &Mixer,
    gain: f32,
) -> Option<()> {
    use std::collections::hash_map::Entry;
    let (id, seq) = (packet.id, packet.seq);
    if s.deaf || packet.room == 0 || packet.room != s.room {
        return None;
    }
    let speaker = match peers.entry(id) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => entry.insert(Speaker {
            decoder: opus::Decoder::new(RATE, opus::Channels::Mono).ok()?,
            last: seq.wrapping_sub(1),
            time: Instant::now(),
        }),
    };
    let delta = seq.wrapping_sub(speaker.last);
    if delta == 0 || delta > i32::MAX as u32 {
        return None;
    }
    let mut decoded = [0.; N];
    if speaker.decoder.get_nb_samples(&packet.payload).ok()? != N {
        return None;
    }
    // Opus PLC for at most two missing 20 ms frames. Never manufacture
    // a long burst of audio for a sequence jump or a pause in speech.
    if (2..=3).contains(&delta) && speaker.time.elapsed() < Duration::from_millis(100) {
        for _ in 1..delta {
            if speaker
                .decoder
                .decode_float(&[], &mut decoded, false)
                .ok()?
                == N
            {
                enqueue(id, &decoded, gain, rate, mix);
            }
        }
    } else if delta > 1 {
        speaker.decoder.reset_state().ok()?;
    }
    if speaker
        .decoder
        .decode_float(&packet.payload, &mut decoded, false)
        .ok()?
        != N
    {
        return None;
    }
    speaker.last = seq;
    speaker.time = Instant::now();
    enqueue(id, &decoded, gain, rate, mix);
    Some(())
}
fn enqueue(id: Id, decoded: &Frame, gain: f32, rate: u32, mix: &Mixer) {
    let mut active = mix.lock().unwrap();
    let q = active.entry(id).or_default();
    let n = rate as usize / 50;
    if q.len() > n * 5 {
        q.clear()
    }
    if q.is_empty() {
        q.resize(n, 0.)
    }
    if rate == RATE {
        q.extend(decoded.iter().map(|sample| sample * gain));
        return;
    }
    for i in 0..n {
        let pos = i as f32 * N as f32 / n as f32;
        let a = pos as usize;
        let y = decoded[a] + (decoded[(a + 1).min(N - 1)] - decoded[a]) * pos.fract();
        q.push_back(y * gain);
    }
}
fn level(frame: &Frame) -> i32 {
    (10. * (frame.iter().map(|v| v * v).sum::<f32>() / N as f32)
        .max(1e-9)
        .log10())
    .round() as i32
}
fn held(key: i32) -> bool {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(key) < 0 }
}

pub(super) struct Test {
    pub controls: Arc<Mutex<Controls>>,
    pub events: Receiver<Update>,
}
impl Test {
    pub(super) fn start(sound: Sound) -> Self {
        let controls = Arc::new(Mutex::new(Controls {
            sound,
            testing: true,
            level: -90,
            ..Default::default()
        }));
        let (ui, events) = mpsc::channel();
        let state = controls.clone();
        std::thread::spawn(move || {
            if let Err(e) = run(None, &state, &ui) {
                let _ = ui.send(Update::Error(format!("无法测试：{e:#}")));
            }
        });
        Self { controls, events }
    }
}
impl Drop for Test {
    fn drop(&mut self) {
        self.controls.lock().unwrap().set_testing(false);
    }
}

// Reopen only the failed side while the device remains available.
struct DeviceStream<T> {
    active: Option<(T, Receiver<String>)>,
    retry: Option<Instant>,
    issue: Option<Arc<str>>,
    label: &'static str,
}
impl<T> DeviceStream<T> {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            issue: None,
            active: None,
            retry: None,
        }
    }
    fn sync_issue(&self, reported: &mut Option<Arc<str>>) {
        if *reported != self.issue {
            reported.clone_from(&self.issue);
        }
    }
    // Monitoring writes directly to the mixer without a network speaker or packet.
    fn poll_output(
        &mut self,
        ui: &Sender<Update>,
        mix: &Mixer,
        open: impl FnOnce(Sender<String>) -> Result<T>,
    ) -> bool {
        let was_open = self.active.is_some();
        self.poll(ui, open);
        let lost = was_open && self.active.is_none();
        if lost {
            mix.lock().unwrap().clear();
        }
        lost
    }
    fn poll(&mut self, ui: &Sender<Update>, open: impl FnOnce(Sender<String>) -> Result<T>) {
        if self.retry.is_some_and(|at| Instant::now() < at) {
            return;
        }
        let error = if let Some((_, errors)) = &self.active {
            match errors.try_recv() {
                Ok(msg) => msg,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => "设备已断开".into(),
            }
        } else {
            let (tx, rx) = mpsc::channel();
            match open(tx) {
                Ok(stream) => {
                    self.active = Some((stream, rx));
                    self.retry = None;
                    self.issue = None;
                    return;
                }
                Err(e) => format!("{e:#}"),
            }
        };
        self.active = None;
        let message = format!("{}：{error}，正在自动重试", self.label);
        if self.issue.is_none() {
            let _ = ui.send(Update::DeviceWarning(message.clone()));
        }
        if self.issue.as_deref() != Some(&message) {
            self.issue = Some(message.into());
        }
        self.retry = Some(Instant::now() + Duration::from_secs(2));
    }
}

pub(super) struct VoiceLink {
    pub conn: quinn::Connection,
    pub id: Id,
    pub incoming: Receiver<QueuedVoice>,
}

pub(super) fn run(
    voice: Option<&VoiceLink>,
    controls: &Arc<Mutex<Controls>>,
    ui: &Sender<Update>,
) -> Result<()> {
    let mut seq = 0u32;
    let shared_playback = controls.lock().unwrap().playback.clone();
    let mix = shared_playback.lock().unwrap().mix.clone();
    loop {
        let mut current = controls.lock().unwrap();
        current.reopen_devices = false;
        if current.room == 0 && !current.testing {
            drop(current);
            let Some(link) = voice else { return Ok(()) };
            if link.conn.close_reason().is_some() {
                return Ok(());
            }
            for _ in link.incoming.try_iter().take(96) {}
            std::thread::sleep(Duration::from_millis(30));
            continue;
        }
        let mut s = current.clone();
        drop(current);
        mix.lock().unwrap().clear();
        let mut input = DeviceStream::new("麦克风");
        let mut output = DeviceStream::new("播放设备");
        let mut network = if let Some(link) = voice {
            let encoder = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip)?;
            Some((link, encoder, Vec::with_capacity(96)))
        } else {
            None
        };
        // No channel bitrate is applied until the first live settings snapshot.
        let mut bitrate = 0;
        let mut peers = HashMap::new();
        let mut next_cleanup = Instant::now();
        let mut hang = 0;
        let mut last_activity = None;
        let mut listening = false;
        loop {
            if voice.is_some_and(|link| link.conn.close_reason().is_some()) {
                return Ok(());
            }
            input.poll(ui, |errors| {
                let (tx, rx) = mpsc::sync_channel(3);
                Ok((capture(tx, controls.clone(), errors, &s.sound.input)?, rx))
            });
            let lost_output = output.poll_output(ui, &mix, |errors| {
                playback(mix.clone(), errors, &s.sound.output)
            });
            let rate = output.active.as_ref().map_or(RATE, |((_, r), _)| *r);
            let frame = if let Some(((_, mic), _)) = &input.active {
                mic.recv_timeout(Duration::from_millis(5)).ok()
            } else {
                std::thread::sleep(Duration::from_millis(5));
                None
            };
            // Measure outside the lock, then publish only a current frame's level.
            let frame = frame.as_ref().map(|f| (f, level(&f.samples)));
            let mut live = controls.lock().unwrap();
            let frame = frame.filter(|(f, _)| f.stamp.matches(&live));
            if let Some((_, db)) = frame {
                live.level = db;
            } else if input.active.is_none() {
                live.level = -90;
            }
            if voice.is_none() && !live.testing {
                return Ok(());
            }
            if (live.room == 0 && !live.testing)
                || live.reopen_devices
                || s.sound.input != live.sound.input
                || s.sound.output != live.sound.output
            {
                live.level = -90;
                live.device_errors = Default::default();
                break;
            }
            input.sync_issue(&mut live.device_errors[0]);
            output.sync_issue(&mut live.device_errors[1]);
            let reset_capture = s.capture_epoch != live.capture_epoch;
            let reset_playback = s.reset_playback_for(&live);
            if reset_capture {
                s = live.clone();
            }
            let requested = live.bitrate;
            drop(live);
            if reset_playback {
                mix.lock().unwrap().clear();
            }
            if s.testing
                && output.active.is_some()
                && let Some((frame, _)) = frame
            {
                enqueue(0, &frame.samples, 1., rate, &mix);
            }
            // Offline monitoring ends here. Online tests still drain incoming voice.
            let Some((link, encoder, packets)) = &mut network else {
                continue;
            };
            if reset_playback || lost_output {
                peers.clear();
                packets.clear();
            }
            if bitrate != requested && sonora::BITRATES.contains(&requested) {
                encoder.set_bitrate(opus::Bitrate::Bits(i32::from(requested) * 1000))?;
                bitrate = requested;
            }
            if reset_capture {
                encoder.reset_state()?;
                hang = 0;
                last_activity = None;
            }
            let enabled = output.active.is_some() && !s.testing && s.room != 0;
            if listening != enabled {
                shared_playback.lock().unwrap().listen(enabled);
                listening = enabled;
            }
            if let Some((frame, db)) = frame {
                let stamp = frame.stamp;
                if !stamp.allowed {
                    hang = 0;
                } else if db >= s.sound.threshold {
                    hang = 14
                } else if hang > 0 {
                    hang -= 1
                }
                if stamp.may_send(&s) && (s.sound.mode != Mode::Auto || hang > 0) {
                    let mut data = vec![0; 1008];
                    data[..4].copy_from_slice(&stamp.room.to_be_bytes());
                    data[4..8].copy_from_slice(&seq.to_be_bytes());
                    let len = encoder.encode_float(&frame.samples, &mut data[8..])?;
                    data.truncate(len + 8);
                    // Encoding can race a mute or a move. Serialize the final permission
                    // check and the nonblocking enqueue with control changes.
                    let live = controls.lock().unwrap();
                    let c = &link.conn;
                    if stamp.may_send(&live) && c.send_datagram(data.into()).is_ok() {
                        seq = seq.wrapping_add(1);
                        let now = Instant::now();
                        if db > -60
                            && last_activity.is_none_or(|t: Instant| {
                                now.duration_since(t) >= Duration::from_millis(100)
                            })
                        {
                            // Activity is independent of the receiver's Opus stream.
                            let _ = c.send_datagram(bytes::Bytes::copy_from_slice(
                                &stamp.room.to_be_bytes(),
                            ));
                            last_activity = Some(now);
                            drop(live);
                            shared_playback
                                .lock()
                                .unwrap()
                                .talking(link.id, stamp.room, now);
                        }
                    } else {
                        encoder.reset_state()?;
                    }
                }
            }
            if s.testing || s.deaf || output.active.is_none() {
                for _ in link.incoming.try_iter().take(96) {}
                continue;
            }
            packets.extend(link.incoming.try_iter().take(96 - packets.len()));
            packets.sort_unstable_by_key(|p| (p.id, p.distance(&peers)));
            let now = Instant::now();
            let mut waiting = None;
            packets.retain(|packet| {
                let playback = shared_playback.lock().unwrap();
                let Some(gain) = playback.gain_for(packet, &mut peers) else {
                    return false;
                };
                if waiting == Some(packet.id) || packet.wait(&peers, &mix, rate, now) {
                    waiting = Some(packet.id);
                    return true;
                }
                unpack(packet, &s, rate, &mut peers, &mix, gain);
                false
            });
            if !peers.is_empty() && now >= next_cleanup {
                next_cleanup = expire_decoders(&mut peers, now);
            }
        }
        shared_playback.lock().unwrap().listen(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn play_packet(
        packet: &QueuedVoice,
        s: &Controls,
        rate: u32,
        peers: &mut HashMap<Id, Speaker>,
        playback: &Playback,
    ) -> Option<()> {
        let gain = playback.gain_for(packet, peers)?;
        unpack(packet, s, rate, peers, &playback.mix, gain)
    }

    #[test]
    fn block_mixer_handles_wrap_clipping_short_tails_and_leftovers() {
        let mix = Mixer::default();
        let mut long: VecDeque<_> = (0..1200)
            .map(|i| if i % 2 == 0 { -0.75 } else { 0.75 })
            .collect();
        long.rotate_left(991);
        {
            let mut queues = mix.lock().unwrap();
            queues.insert(1, long);
            queues.insert(2, VecDeque::from(vec![0.5; 513]));
            queues.insert(3, VecDeque::from(vec![-0.5; 2]));
        }
        let mut out = [0f32; 2 * 1027];
        mix_output(&mut out, 2, &mix);
        for (i, frame) in out.as_chunks::<2>().0.iter().enumerate() {
            let mut sum: f32 = if i % 2 == 0 { 0.75 } else { -0.75 };
            if (2..513).contains(&i) {
                sum += 0.5;
            }
            assert_eq!(*frame, [sum.clamp(-1., 1.); 2]);
        }
        let queues = mix.lock().unwrap();
        assert_eq!(queues.len(), 1);
        assert_eq!(queues[&1].len(), 173);
        assert_eq!(queues[&1][0], -0.75);
    }

    #[test]
    fn mixer_fills_silence_when_idle_or_busy_and_drains_stereo() {
        let mix = Mixer::default();
        let mut out = [0u16; 4];
        mix_output(&mut out, 2, &mix);
        assert_eq!(out, [32768; 4]);
        let mut samples = [1f32; 4];
        let mut queues = mix.lock().unwrap();
        queues.insert(1, VecDeque::from([0.25, -0.5]));
        mix_output(&mut samples, 2, &mix);
        assert_eq!(samples, [0.; 4]);
        drop(queues);
        mix_output(&mut samples, 2, &mix);
        assert_eq!(samples, [0.25, 0.25, -0.5, -0.5]);
        assert!(mix.lock().unwrap().is_empty());
    }

    #[test]
    fn decoder_cleanup_tracks_the_earliest_expiry_after_activity() {
        let start = Instant::now();
        let mut peers = HashMap::new();
        for id in [1, 2] {
            peers.insert(
                id,
                Speaker {
                    decoder: opus::Decoder::new(RATE, opus::Channels::Mono).unwrap(),
                    last: 1,
                    time: start,
                },
            );
        }
        let next = expire_decoders(&mut peers, start);
        assert_eq!(next, start + Duration::from_secs(8));
        peers.get_mut(&2).unwrap().time += Duration::from_secs(3);
        let later = expire_decoders(&mut peers, next);
        assert_eq!(later, next + Duration::from_secs(3));
        assert!(peers.contains_key(&2) && !peers.contains_key(&1));
        expire_decoders(&mut peers, later);
        assert!(peers.is_empty());
    }

    #[test]
    fn volume_edits_only_report_effective_changes() {
        let mut p = Playback::default();
        assert!(p.change_volume(7, |v| v.set(100)).is_none());
        let next = p.change_volume(7, |v| v.set(v.percent() + 1)).unwrap();
        assert_eq!(next.percent(), 101);
        p.change_volume(7, |v| v.set(MemberVolume::MAX));
        assert!(p.change_volume(7, |v| v.set(v.percent() + 1)).is_none());
        assert!(!p.listen_dirty);
    }

    #[test]
    fn input_resampling_handles_native_rate_and_split_buffers() {
        for (rate, count) in [(RATE, 960), (44100, 882), (96000, 1920)] {
            let samples: Vec<_> = (0..count).map(|i| i as f32 / count as f32).collect();
            let render = |chunk| {
                let (mut phase, mut prev) = (0, 0.);
                let mut result = Vec::new();
                for part in samples.chunks(chunk) {
                    resample_input(part.iter().copied(), rate, &mut phase, &mut prev, |x| {
                        result.push(x)
                    });
                }
                result
            };
            let output = render(37);
            assert_eq!(output.len(), N);
            assert_eq!(output, render(count));
            if rate == RATE {
                assert_eq!(output, samples);
            }
        }
    }

    fn open_mic() -> Controls {
        Controls {
            sound: Sound {
                mode: Mode::Open,
                ..Default::default()
            },
            room: 1,
            ..Default::default()
        }
    }
    #[test]
    fn playback_resets_once_on_deafen_and_when_changing_sources() {
        let mut s = open_mic();
        let mut next = s.clone();
        next.set_status(false, true);
        assert!(s.reset_playback_for(&next));
        s = next.clone();
        assert!(!s.reset_playback_for(&next));
        next.set_channel(1, 192);
        assert!(!s.reset_playback_for(&next));
        next.set_channel(2, 192);
        assert!(s.reset_playback_for(&next));
        s = next.clone();
        next.set_testing(true);
        assert!(s.reset_playback_for(&next));
        assert!(next.reset_playback_for(&s));
        assert!(!next.reset_playback_for(&next));
    }

    fn stamp(s: &Controls) -> CaptureStamp {
        CaptureStamp::at(s, Instant::now(), Duration::ZERO, true).unwrap()
    }
    #[test]
    fn queued_audio_never_crosses_channels_or_an_immediate_return() {
        let mut s = open_mic();
        let first = stamp(&s);
        s.set_channel(1, 128);
        assert!(first.may_send(&s));
        s.set_channel(2, 64);
        assert!(!first.may_send(&s));
        assert!(stamp(&s).may_send(&s));
        s.set_channel(1, 64);
        assert!(!first.may_send(&s));
        s.set_channel(0, 0);
        assert!(!stamp(&s).may_send(&s));
    }
    #[test]
    fn only_effective_capture_changes_invalidate_queued_frames() {
        let mut s = open_mic();
        let initial = stamp(&s);
        s.set_status(false, false);
        s.set_binding(false);
        s.set_testing(false);
        s.set_typing(true);
        s.set_threshold(s.sound.threshold);
        s.set_sound(&s.sound.clone());
        assert!(initial.matches(&s));
        s.set_threshold(-35);
        assert!(!initial.matches(&s));
        let updated = stamp(&s);
        s.set_sound(&Sound::default());
        assert!(!updated.matches(&s));
        let typed = stamp(&s);
        s.set_typing(false);
        assert!(!typed.matches(&s));
    }

    #[test]
    fn mute_test_and_deafen_invalidate_partial_and_queued_frames() {
        let transitions: [fn(&mut Controls); 4] = [
            |s| s.set_status(!s.muted, s.deaf),
            |s| s.set_status(s.muted, !s.deaf),
            |s| s.set_testing(!s.testing),
            |s| s.set_binding(!s.binding),
        ];
        for toggle in transitions {
            let mut s = open_mic();
            let before = stamp(&s);
            toggle(&mut s);
            let blocked = stamp(&s);
            assert!(!blocked.may_send(&s));
            assert!(!before.may_send(&s));
            toggle(&mut s);
            assert!(!blocked.may_send(&s));
            assert!(!before.may_send(&s));
            let switched = s.changed_at.unwrap();
            let block = Duration::from_millis(10);
            assert!(CaptureStamp::at(&s, switched, block, true).is_none());
            assert!(
                CaptureStamp::at(&s, switched + block, block, true)
                    .unwrap()
                    .may_send(&s)
            );
            assert!(
                !CaptureStamp::at(&s, switched + block, block, false)
                    .unwrap()
                    .may_send(&s)
            );
        }
    }
    #[test]
    fn missing_devices_fall_back_in_one_update() {
        let mut sound = Sound {
            input: "Mic".into(),
            output: "Speakers".into(),
            ..Default::default()
        };
        let missing = [DeviceStatus::Missing, DeviceStatus::Missing];
        assert!(sound.reset_missing_devices(&missing));
        assert!(!sound.reset_missing_devices(&missing));
        assert!(sound.input.is_empty() && sound.output.is_empty());
        sound.output = "Headset".into();
        assert!(
            !sound.reset_missing_devices(&[DeviceStatus::Default(None), DeviceStatus::Selected])
        );
        assert_eq!(sound.output, "Headset");
    }

    #[test]
    fn output_loss_discards_monitor_audio_before_recovery() {
        let (tx, _rx) = mpsc::channel();
        let mix = Mixer::default();
        let mut stream = DeviceStream::new("播放设备");
        assert!(!stream.poll_output(&tx, &mix, Ok));
        enqueue(0, &[0.5; N], 1., RATE, &mix);
        assert!(!stream.poll_output(&tx, &mix, |_| unreachable!()));
        assert!(!mix.lock().unwrap().is_empty());
        stream
            .active
            .as_ref()
            .unwrap()
            .0
            .send("disconnected".into())
            .unwrap();
        assert!(stream.poll_output(&tx, &mix, |_| unreachable!()));
        assert!(mix.lock().unwrap().is_empty());
        stream.retry = Some(Instant::now());
        assert!(!stream.poll_output(&tx, &mix, Ok));
        let mut out = [1f32; 8];
        mix_output(&mut out, 2, &mix);
        assert_eq!(out, [0.; 8]);
    }

    #[test]
    fn stream_retries_without_spamming_or_reopening_a_healthy_device() {
        let (tx, rx) = mpsc::channel();
        let mut stream = DeviceStream::new("麦克风");
        stream.poll(&tx, Ok);
        stream.poll(&tx, |_| panic!("healthy stream reopened"));
        stream
            .active
            .as_ref()
            .unwrap()
            .0
            .send("test failure".into())
            .unwrap();
        stream.poll(&tx, |_| unreachable!());
        assert!(stream.active.is_none());
        assert!(stream.issue.as_ref().unwrap().contains("test failure"));
        let mut reported = None;
        stream.sync_issue(&mut reported);
        let first = reported.clone().unwrap();
        stream.retry = Some(Instant::now());
        stream.poll(&tx, |_| anyhow::bail!("test failure"));
        stream.sync_issue(&mut reported);
        assert!(Arc::ptr_eq(&first, reported.as_ref().unwrap()));
        assert!(Arc::ptr_eq(&first, stream.issue.as_ref().unwrap()));
        stream.poll(&tx, |_| panic!("retry too early"));
        stream.retry = Some(Instant::now());
        stream.poll(&tx, |_| anyhow::bail!("still unavailable"));
        assert_eq!(rx.try_iter().count(), 1);
        assert!(stream.issue.as_ref().unwrap().contains("still unavailable"));
        stream.sync_issue(&mut reported);
        assert_eq!(reported, stream.issue);
        stream.retry = Some(Instant::now());
        stream.poll(&tx, Ok);
        stream.sync_issue(&mut reported);
        assert!(reported.is_none());
        assert!(stream.active.is_some() && stream.retry.is_none() && stream.issue.is_none());
    }
    #[test]
    fn listening_changes_survive_a_full_command_queue() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let mut p = Playback::default();
        p.listen(true);
        p.sync_listening(&tx);
        p.change_volume(7, MemberVolume::toggle_block);
        p.sync_listening(&tx);
        assert!(
            matches!(rx.try_recv(), Ok(sonora::Command::Listen { enabled: true, blocked }) if blocked.is_empty())
        );
        p.sync_listening(&tx);
        assert!(
            matches!(rx.try_recv(), Ok(sonora::Command::Listen { enabled: true, blocked }) if blocked == [7])
        );
        p.change_volume(7, MemberVolume::toggle_block);
        p.listen(false);
        p.sync_listening(&tx);
        assert!(
            matches!(rx.try_recv(), Ok(sonora::Command::Listen { enabled: false, blocked }) if blocked.is_empty())
        );
        p.sync_listening(&tx);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn blocking_removes_only_that_member_and_discards_pre_resume_packets() {
        let mut p = Playback::default();
        let mut peers = HashMap::new();
        let packet = || {
            QueuedVoice::parse(bytes::Bytes::from_static(&[
                0, 0, 0, 7, 0, 0, 0, 1, 0, 0, 0, 2, 1,
            ]))
            .unwrap()
        };
        let queued = packet();
        peers.insert(
            7,
            Speaker {
                decoder: opus::Decoder::new(RATE, opus::Channels::Mono).unwrap(),
                last: 1,
                time: queued.received,
            },
        );
        for id in [7, 8] {
            enqueue(id, &[0.3; N], 1., RATE, &p.mix);
            p.talking(id, 1, Instant::now());
        }
        p.change_volume(7, MemberVolume::toggle_block);
        assert!(!p.mix.lock().unwrap().contains_key(&7));
        assert_eq!(p.mix.lock().unwrap()[&8].len(), 2 * N);
        assert!(p.gain_for(&queued, &mut peers).is_none());
        assert!(!peers.contains_key(&7));
        let blocked = packet();
        p.change_volume(7, MemberVolume::toggle_block);
        assert!(p.gain_for(&queued, &mut peers).is_none());
        assert!(p.gain_for(&blocked, &mut peers).is_none());
        let mut fresh = packet();
        fresh.received = p.resume_after[&7] + Duration::from_millis(1);
        assert_eq!(p.gain_for(&fresh, &mut peers), Some(VOICE_PLAYBACK_GAIN));
        let mut active = p.drain_activity().map(|(id, _)| id).collect::<Vec<_>>();
        active.sort_unstable();
        assert_eq!(active, [7, 8]);
        enqueue(7, &[0.3; N], 1., RATE, &p.mix);
        p.change_volume(7, |v| v.set(0));
        assert!(!p.mix.lock().unwrap().contains_key(&7));
    }
    #[test]
    fn activity_is_coalesced_at_capture_time_not_replayed_at_poll_time() {
        let mut p = Playback::default();
        let now = Instant::now();
        for i in 0..10000 {
            p.talking(7, 1, now + Duration::from_millis(i));
        }
        p.talking(7, 1, now);
        assert_eq!(
            p.drain_activity().collect::<Vec<_>>(),
            vec![(7, (1, now + Duration::from_millis(9999)))]
        );
        assert_eq!(p.drain_activity().count(), 0);
    }
    #[test]
    fn voice_header_is_checked_before_queueing() {
        for size in [0, 12, 1013] {
            assert!(QueuedVoice::parse(vec![0; size].into()).is_none());
        }
        let p = QueuedVoice::parse(bytes::Bytes::from_static(&[
            0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0, 5, 6,
        ]))
        .unwrap();
        assert_eq!((p.id, p.room, p.seq), (3, 4, 5));
        assert_eq!(&p.payload[..], &[6]);
    }

    #[test]
    fn opus_short_gaps_wait_briefly_and_large_jumps_do_not_fill_the_queue() {
        let mut encoder =
            opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let tone: Frame = std::array::from_fn(|i| (i as f32 * 0.08).sin() * 0.2);
        let data = encoder.encode_vec_float(&tone, 1000).unwrap();
        let packet = |seq: u32| {
            let mut bytes = vec![0, 0, 0, 7, 0, 0, 0, 1];
            bytes.extend(seq.to_be_bytes());
            bytes.extend_from_slice(&data);
            QueuedVoice::parse(bytes.into()).unwrap()
        };
        let mut peers = HashMap::new();
        let playback = Playback::default();
        let mix = playback.mix.clone();
        let s = open_mic();
        play_packet(&packet(u32::MAX), &s, RATE, &mut peers, &playback);
        let next = packet(1);
        assert!(next.wait(&peers, &mix, RATE, next.received));
        assert!(!next.wait(
            &peers,
            &mix,
            RATE,
            next.received + Duration::from_millis(10)
        ));
        play_packet(&next, &s, RATE, &mut peers, &playback);
        assert_eq!(mix.lock().unwrap()[&7].len(), 4 * N);
        assert!(play_packet(&packet(0), &s, RATE, &mut peers, &playback).is_none());
        play_packet(&packet(9000), &s, RATE, &mut peers, &playback);
        assert_eq!(mix.lock().unwrap()[&7].len(), 5 * N);
    }

    #[test]
    fn typing_blocks_push_until_release() {
        let mut push = PushToTalk::default();
        assert!(push.active(false, true));
        assert!(!push.active(true, true));
        assert!(!push.active(false, true));
        assert!(!push.active(false, false));
        assert!(push.active(false, true));
        assert!(!push.active(true, false));
        assert!(!push.active(true, true));
    }
    #[test]
    #[ignore = "enumerates audio hardware on the host"]
    fn enumerate_playback_and_capture() {
        for input in [false, true] {
            let choices = names(input);
            assert!(probe(input, "Sonora-absent-device-for-test") == DeviceStatus::Missing);
            assert!(matches!(probe(input, ""), DeviceStatus::Default(Some(_))));
            println!(
                "{} physical {} devices",
                choices.len() - 1,
                if input { "input" } else { "output" }
            );
            assert!(choices.len() > 1);
            assert!(choices[0].is_empty());
            assert!(probe(input, &choices[1]) == DeviceStatus::Selected);
            let chosen = device(input, &choices[1]).unwrap();
            if input {
                chosen.default_input_config().unwrap();
            } else {
                chosen.default_output_config().unwrap();
            }
        }
    }
    #[test]
    fn sound_binding_roundtrip() {
        assert_eq!(Sound::default().binding, 0x56);
        let custom = Sound {
            binding: 0x78,
            ..Default::default()
        };
        assert_eq!(
            serde_json::from_slice::<Sound>(&serde_json::to_vec(&custom).unwrap())
                .unwrap()
                .key_name(),
            "F9"
        );
        let mut invalid = serde_json::to_value(&custom).unwrap();
        invalid.as_object_mut().unwrap().remove("binding");
        assert!(serde_json::from_value::<Sound>(invalid).is_err());
    }
    #[test]
    fn microphone_monitor_and_bitrates() {
        let mix = Mixer::default();
        let tone: Frame = std::array::from_fn(|i| (i as f32 * 0.075).sin() * 0.45);
        enqueue(0, &tone, 1., RATE, &mix);
        let queue = &mix.lock().unwrap()[&0];
        assert!(queue.iter().skip(N).copied().eq(tone));
        let mut encoder =
            opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        assert_eq!(sonora::BITRATES, [16, 64, 128, 192]);
        assert_eq!(sonora::DEFAULT_BITRATE, 64);
        let mut decoder = opus::Decoder::new(RATE, opus::Channels::Mono).unwrap();
        for bitrate in sonora::BITRATES {
            let rate = opus::Bitrate::Bits(i32::from(bitrate) * 1000);
            encoder.set_bitrate(rate).unwrap();
            assert_eq!(encoder.get_bitrate().unwrap(), rate);
            let packet = encoder.encode_vec_float(&tone, 1000).unwrap();
            let mut decoded = [0.; N];
            assert_eq!(
                decoder.decode_float(&packet, &mut decoded, false).unwrap(),
                N
            );
        }
    }
    #[test]
    fn member_volume_preserves_the_last_audible_level() {
        let mut volume = MemberVolume::default();
        assert_eq!(volume.percent(), 100);
        volume.toggle_block();
        assert_eq!(volume.percent(), 0);
        volume.toggle_block();
        assert_eq!(volume.percent(), 100);
        volume.set(175);
        volume.toggle_block();
        assert_eq!(volume.percent(), 0);
        volume.toggle_block();
        assert_eq!(volume.percent(), 175);
        volume.set(0);
        assert_eq!(volume.percent(), 0);
        volume.set(55);
        assert_eq!(volume.percent(), 55);
        volume.set(501);
        assert_eq!(volume.percent(), 500);
    }

    #[test]
    fn default_voice_playback_doubles_decoded_samples_only() {
        let mut encoder =
            opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let tone: Frame = std::array::from_fn(|i| (i as f32 * 0.08).sin() * 0.15);
        let data = encoder.encode_vec_float(&tone, 1000).unwrap();
        let mut decoder = opus::Decoder::new(RATE, opus::Channels::Mono).unwrap();
        let mut decoded = [0.; N];
        assert_eq!(decoder.decode_float(&data, &mut decoded, false).unwrap(), N);
        let mut packet = vec![0, 0, 0, 7, 0, 0, 0, 1, 0, 0, 0, 1];
        packet.extend_from_slice(&data);
        let controls = Controls {
            room: 1,
            ..Default::default()
        };
        let playback = Playback::default();
        let mix = playback.mix.clone();
        assert_eq!(
            play_packet(
                &QueuedVoice::parse(packet.into()).unwrap(),
                &controls,
                RATE,
                &mut HashMap::new(),
                &playback
            ),
            Some(())
        );
        enqueue(0, &decoded, 1., RATE, &mix);
        let queues = mix.lock().unwrap();
        assert_eq!(queues[&7].len(), 2 * N);
        for (i, sample) in decoded.iter().enumerate() {
            assert_eq!(queues[&0][N + i], *sample);
            assert!((queues[&7][N + i] - 2. * sample).abs() < 1e-6);
        }
    }

    #[test]
    fn volume_scales_only_the_selected_speaker() {
        let mut encoder =
            opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let tone: Frame = std::array::from_fn(|i| (i as f32 * 0.08).sin() * 0.2);
        let data = encoder.encode_vec_float(&tone, 1000).unwrap();
        let controls = Controls {
            room: 1,
            ..Default::default()
        };
        let mut volume = MemberVolume::default();
        for percent in [0, 50, 100, 175, 200, 500] {
            volume.set(percent);
            let mut playback = Playback::default();
            playback.change_volume(7, |v| *v = volume);
            let mix = playback.mix.clone();
            let mut peers = HashMap::new();
            for id in [7u8, 8] {
                let mut packet = vec![0, 0, 0, id, 0, 0, 0, 1, 0, 0, 0, 1];
                packet.extend_from_slice(&data);
                play_packet(
                    &QueuedVoice::parse(packet.into()).unwrap(),
                    &controls,
                    RATE,
                    &mut peers,
                    &playback,
                );
            }
            let queues = mix.lock().unwrap();
            assert!(queues[&8].iter().any(|sample| sample.abs() > 0.05));
            if percent == 0 {
                assert!(!queues.contains_key(&7));
            } else {
                for (changed, default) in queues[&7].iter().zip(&queues[&8]) {
                    assert!((changed - default * percent as f32 / 100.).abs() < 1e-6);
                }
            }
        }
    }
    #[test]
    fn opus_resampling_and_isolation() {
        let mut encoder =
            opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let tone: Frame = std::array::from_fn(|i| (i as f32 * 0.08).sin() * 0.3);
        assert!((-20..-10).contains(&level(&tone)));
        let mut packet = vec![0, 0, 0, 7, 0, 0, 0, 1, 0, 0, 0, 2];
        packet.extend(encoder.encode_vec_float(&tone, 1000).unwrap());
        let mut packet = QueuedVoice::parse(packet.into()).unwrap();
        let mut s = Controls::default();
        let playback = Playback::default();
        let mix = playback.mix.clone();
        let mut peers = HashMap::new();
        assert!(play_packet(&packet, &s, 44100, &mut peers, &playback).is_none());
        packet.room = 0;
        assert!(play_packet(&packet, &s, 44100, &mut peers, &playback).is_none());
        packet.room = 1;
        s.room = 1;
        assert_eq!(
            play_packet(&packet, &s, 44100, &mut peers, &playback),
            Some(())
        );
        assert!(play_packet(&packet, &s, 44100, &mut peers, &playback).is_none());
        let guard = mix.lock().unwrap();
        assert_eq!(guard[&7].len(), 1764);
        assert!(guard[&7].iter().any(|x| x.abs() > 0.05));
    }
}
