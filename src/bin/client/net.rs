use super::audio::{self, Controls};
use anyhow::{Context, Result, ensure};
use quinn::{ClientConfig, Endpoint, crypto::rustls::QuicClientConfig};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto,
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use sonora::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use tokio::{sync::mpsc as queue, time::timeout};

pub(super) enum Update {
    DeviceWarning(String),
    Quality(Quality),
    Control(Event),
    Error(String),
    Joined {
        hash: String,
        id: Id,
        state: State,
        status: (bool, bool),
    },
    Closed(String),
}
pub(super) struct Transfer {
    pub request: avatar::Request,
    pub body: Vec<u8>,
    pub reply: tokio::sync::oneshot::Sender<Result<Vec<u8>>>,
}
pub(super) struct Link {
    pub transfers: queue::Sender<Transfer>,
    pub commands: queue::Sender<Command>,
    pub events: mpsc::Receiver<Update>,
    pub controls: Arc<Mutex<Controls>>,
    pub playback: Arc<Mutex<audio::Playback>>,
    stopped: mpsc::Receiver<()>,
}
impl Drop for Link {
    fn drop(&mut self) {
        {
            let mut controls = self.controls.lock().unwrap();
            let deaf = controls.deaf;
            controls.set_status(true, deaf);
        }
        let _ = self.commands.try_send(Command::Logout);
        // Allow the worker to deliver the final QUIC frame even on window close.
        let _ = self.stopped.recv_timeout(Duration::from_millis(250));
    }
}
pub(super) fn start(addr: String, pin: Option<String>, login: Command, controls: Controls) -> Link {
    let (transfers, files) = queue::channel(4);
    let (commands, rx) = queue::channel(64);
    let (tx, events) = mpsc::channel();
    let (done, stopped) = mpsc::channel();
    let playback = controls.playback.clone();
    let controls = Arc::new(Mutex::new(controls));
    let state = controls.clone();
    std::thread::spawn(move || {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(anyhow::Error::from)
            .and_then(|rt| rt.block_on(connect(addr, pin, login, state, rx, files, tx.clone())));
        let reason = match result {
            Ok(()) => "已断开连接".to_owned(),
            Err(e) => format!("{e:#}"),
        };
        let _ = tx.send(Update::Closed(reason));
        let _ = done.send(());
    });
    Link {
        transfers,
        commands,
        events,
        controls,
        playback,
        stopped,
    }
}
pub(super) fn address(s: &str) -> String {
    let s = s.trim();
    if let Ok(ip) = s.parse::<std::net::IpAddr>() {
        return std::net::SocketAddr::new(ip, PORT).to_string();
    }
    if s.contains(':') {
        s.to_lowercase()
    } else {
        format!("{}:{PORT}", s.to_lowercase())
    }
}

/// Normalize the endpoint without requiring the server to be online.
pub(super) fn bookmark_address(raw: &str) -> Option<String> {
    let normalized = address(raw);
    if normalized.len() > 255
        || normalized
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    if let Ok(socket) = normalized.parse::<std::net::SocketAddr>() {
        return (socket.port() != 0).then(|| socket.to_string());
    }
    let (host, port) = normalized.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    if port == 0
        || host.trim_end_matches('.').split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || !label
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        })
    {
        return None;
    }
    Some(format!("{host}:{port}"))
}

// Verify the handshake signature here. Compare the host's saved certificate
// fingerprint immediately after the handshake, before sending any credentials.
#[derive(Debug)]
struct Pinned(Arc<crypto::CryptoProvider>);
impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        crypto::verify_tls12_signature(m, c, s, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        crypto::verify_tls13_signature(m, c, s, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
pub(super) fn endpoint(v6: bool) -> Result<Endpoint> {
    // Use the same ring provider as quinn's rustls-ring backend.
    #[allow(deprecated)]
    let provider = Arc::new(crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned(provider)))
        .with_no_client_auth();
    let mut cfg = ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    cfg.transport_config(Arc::new(transport()));
    let mut ep = Endpoint::client(if v6 { "[::]:0" } else { "0.0.0.0:0" }.parse()?)?;
    ep.set_default_client_config(cfg);
    Ok(ep)
}
fn channel_audio(state: &State, room: Id) -> Result<(Id, u16)> {
    ensure!(
        state.rooms.iter().all(|r| BITRATES.contains(&r.bitrate)),
        "频道码率无效"
    );
    if room == WAITING {
        return Ok((room, 0));
    }
    let channel = state.room(room).context("服务器状态缺少当前频道")?;
    Ok((room, channel.bitrate))
}

// Move the microphone on the network thread immediately, before the UI's
// next poll. Changes concerning another user must never change our route.
fn update_audio(change: &Change, id: Id, controls: &Mutex<Controls>) -> Result<()> {
    match change {
        Change::Moved {
            id: who,
            room,
            bitrate,
        } if *who == id => {
            ensure!(
                if *room == WAITING {
                    *bitrate == 0
                } else {
                    BITRATES.contains(bitrate)
                },
                "频道码率无效"
            );
            controls.lock().unwrap().set_channel(*room, *bitrate);
        }
        Change::RoomSaved(r) => {
            ensure!(
                r.id != WAITING && BITRATES.contains(&r.bitrate),
                "频道码率无效"
            );
            let mut ctl = controls.lock().unwrap();
            if ctl.room == r.id {
                ctl.set_channel(r.id, r.bitrate);
            }
        }
        Change::RoomDeleted(room) => {
            let mut ctl = controls.lock().unwrap();
            if ctl.room == *room {
                ctl.set_channel(WAITING, 0);
            }
        }
        Change::Left(who) if *who == id => anyhow::bail!("已离开服务器"),
        _ => {}
    }
    Ok(())
}

const LOSS_WINDOW: Duration = Duration::from_secs(30);

#[derive(Default)]
struct LossWindow {
    samples: VecDeque<(Instant, u64, u64)>,
}

impl LossWindow {
    fn sample(&mut self, now: Instant, path: &quinn::PathStats) -> Option<u16> {
        // Quinn's lost_packets already excludes MTU probes, sent_packets does not.
        let sent = path.sent_packets.saturating_sub(path.sent_plpmtud_probes);
        let lost = path.lost_packets;
        if self
            .samples
            .back()
            .is_some_and(|&(_, s, l)| sent < s || lost < l)
        {
            self.samples.clear();
        }
        self.samples.push_back((now, sent, lost));
        while self
            .samples
            .front()
            .is_some_and(|&(at, _, _)| now.duration_since(at) > LOSS_WINDOW)
        {
            self.samples.pop_front();
        }
        let &(_, initial_sent, initial_lost) = self.samples.front()?;
        let sent = sent - initial_sent;
        if sent == 0 {
            return None;
        }
        let lost = (lost - initial_lost).min(sent);
        Some((1000.0 * lost as f64 / sent as f64).round() as u16)
    }

    fn report(&mut self, now: Instant, stats: &quinn::ConnectionStats) -> Quality {
        // Until the first ACK, the path can still contain Quinn's initial RTT.
        let path = &stats.path;
        Quality {
            ms: (stats.frame_rx.acks != 0 && !path.rtt.is_zero())
                .then_some(path.rtt.as_millis() as u32),
            loss_tenths: self.sample(now, path),
        }
    }
}

async fn connect(
    addr: String,
    pin: Option<String>,
    login: Command,
    controls: Arc<Mutex<Controls>>,
    mut input: queue::Receiver<Command>,
    mut files: queue::Receiver<Transfer>,
    ui: mpsc::Sender<Update>,
) -> Result<()> {
    let handshake = async {
        let remote = tokio::net::lookup_host(&addr)
            .await?
            .min_by_key(std::net::SocketAddr::is_ipv6)
            .context("地址无效")?;
        let ep = endpoint(remote.is_ipv6())?;
        let conn = ep.connect(remote, "sonora.local")?.await?;
        let identity = conn
            .peer_identity()
            .context("没有证书")?
            .downcast::<Vec<CertificateDer<'static>>>()
            .ok()
            .context("未知证书")?;
        let hash = fingerprint(identity.first().context("缺少证书")?);
        ensure!(
            pin.as_ref().is_none_or(|v| v == &hash),
            "服务器证书已改变，已停止连接。请先与管理员核对指纹。"
        );
        let (mut tx, mut rx) = conn.open_bi().await?;
        send(&mut tx, &login).await?;
        let first = recv::<Event>(&mut rx, 65536).await?;
        let id = match first {
            Event::Welcome(id) => id,
            Event::Bye(reason) => anyhow::bail!(reason),
            _ => anyhow::bail!("服务器响应错误"),
        };
        // Welcome assigns the ID. Only the first snapshot confirms the role.
        let requested_admin = matches!(&login, Command::Login { admin, .. } if !admin.is_empty());
        let state = match recv(&mut rx, 512 * 1024).await? {
            Event::Snapshot(state) => state,
            Event::Bye(reason) => anyhow::bail!(reason),
            _ => anyhow::bail!("服务器未返回初始成员信息"),
        };
        let me = state.user(id).context("服务器状态缺少当前成员")?;
        ensure!(
            !requested_admin || me.admin,
            "服务器未确认管理员权限，请检查管理密钥"
        );
        let audio = channel_audio(&state, me.room)?;
        let status = (me.muted, me.deaf);
        let joined = Update::Joined {
            hash,
            id,
            state,
            status,
        };
        Ok::<_, anyhow::Error>((ep, conn, tx, rx, id, joined, audio))
    };
    let (ep, conn, mut tx, mut rx, id, joined, audio) = tokio::select! {
        r=timeout(Duration::from_secs(9),handshake)=>r.context("连接超时，请检查服务器和 UDP 端口")??,
        _=input.recv()=>return Ok(())
    };
    {
        let mut ctl = controls.lock().unwrap();
        ctl.set_channel(audio.0, audio.1);
    }
    ui.send(joined).ok();
    let images = conn.clone();
    tokio::spawn(async move {
        while let Some(transfer) = files.recv().await {
            // Return the original buffer on successful upload for the local cache.
            let uploading = matches!(transfer.request, avatar::Request::Put(_));
            let result = avatar::transfer(&images, transfer.request, &transfer.body)
                .await
                .map(|response| if uploading { transfer.body } else { response });
            let _ = transfer.reply.send(result);
        }
    });
    let (voice, frames) = mpsc::sync_channel(96);
    let audio_link = audio::VoiceLink {
        conn: conn.clone(),
        id,
        incoming: frames,
    };
    let state = controls.clone();
    let notifications = ui.clone();
    std::thread::spawn(move || {
        if let Err(e) = audio::run(Some(&audio_link), &state, &notifications) {
            notifications
                .send(Update::Error(format!("语音不可用：{e:#}")))
                .ok();
        }
    });
    let read = async {
        loop {
            let msg = recv::<Event>(&mut rx, 512 * 1024).await?;
            if let Event::Bye(s) = msg {
                anyhow::bail!(s)
            }
            match &msg {
                Event::Delta(change) => update_audio(change, id, &controls)?,
                Event::Welcome(_) | Event::Snapshot(_) => anyhow::bail!("重复的登录状态"),
                _ => {}
            }
            if ui.send(Update::Control(msg)).is_err() {
                return Ok(());
            }
        }
    };
    let write = async {
        // The first tick establishes a fresh baseline for this connection.
        let mut loss = LossWindow::default();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let cmd = tokio::select! {
                request = input.recv() => match request {
                    None | Some(Command::Logout) => break,
                    Some(cmd) => cmd,
                },
                _ = tick.tick() => {
                    let report = loss.report(Instant::now(), &conn.stats());
                    if ui.send(Update::Quality(report)).is_err() {
                        break;
                    }
                    Command::ReportQuality(report)
                }
            };
            send(&mut tx, &cmd).await?;
        }
        send(&mut tx, &Command::Logout).await?;
        tx.finish()?;
        let _ = timeout(Duration::from_millis(120), conn.closed()).await;
        Ok::<(), anyhow::Error>(())
    };
    let playback = controls.lock().unwrap().playback.clone();
    let receive_voice = async {
        loop {
            let packet = match conn.read_datagram().await {
                Ok(packet) => packet,
                Err(e) => return Err(e.into()),
            };
            if packet.len() == 8 {
                let sender = Id::from_be_bytes(packet[..4].try_into().unwrap());
                let room = Id::from_be_bytes(packet[4..].try_into().unwrap());
                playback
                    .lock()
                    .unwrap()
                    .talking(sender, room, Instant::now());
            } else if let Some(frame) = audio::QueuedVoice::parse(packet) {
                let _ = voice.try_send(frame);
            }
        }
    };
    let result = tokio::select! {
        r = read => r,
        r = write => r,
        r = receive_voice => r,
    };
    conn.close(0u8.into(), b"bye");
    let _ = timeout(Duration::from_millis(110), ep.wait_idle()).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_and_reported_quality_match_over_quic() -> Result<()> {
        let cert = rcgen::generate_simple_self_signed(vec!["sonora.local".into()])?;
        let tls = quinn::ServerConfig::with_single_cert(
            vec![cert.cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()).into(),
        )?;
        let server = Endpoint::server(tls, "127.0.0.1:0".parse()?)?;
        let login = Command::Login {
            version: PROTOCOL,
            nick: "Alice".into(),
            identity: "a".repeat(32),
            password: String::new(),
            admin: String::new(),
            muted: false,
            deaf: false,
        };
        let link = start(
            server.local_addr()?.to_string(),
            None,
            login,
            Controls::default(),
        );
        timeout(Duration::from_secs(6), async {
            let conn = server.accept().await.context("no client")?.await?;
            let (mut tx, mut rx) = conn.accept_bi().await?;
            assert!(matches!(
                recv::<Command>(&mut rx, 4096).await?,
                Command::Login { .. }
            ));
            send(&mut tx, &Event::Welcome(1)).await?;
            send(&mut tx, &Event::Snapshot(waiting_state())).await?;
            let mut received = Vec::new();
            for _ in 0..2 {
                let Command::ReportQuality(report) = recv::<Command>(&mut rx, 4096).await? else {
                    anyhow::bail!("expected quality report");
                };
                received.push(report);
            }
            assert_eq!(received[0].loss_tenths, None);
            assert!(received[1].ms.is_some() && received[1].loss_tenths.is_some());
            let local = link
                .events
                .try_iter()
                .filter_map(|update| match update {
                    Update::Quality(q) => Some(q),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(local, received);
            conn.close(0u8.into(), b"done");
            Ok::<_, anyhow::Error>(())
        })
        .await?
    }

    #[test]
    fn client_metrics_use_smoothed_rtt_and_weighted_uplink_deltas() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut window = LossWindow::default();
        let mut stats = quinn::ConnectionStats::default();
        stats.path.rtt = Duration::from_millis(333);
        stats.path.sent_packets = 1200;
        stats.path.lost_packets = 75;
        assert_eq!(window.report(at(0), &stats), Quality::default());
        stats.frame_rx.acks = 1;
        stats.path.rtt = Duration::from_micros(68090);
        stats.path.sent_packets += 104;
        stats.path.sent_plpmtud_probes += 4;
        stats.path.lost_plpmtud_probes += 2;
        stats.path.lost_packets += 3;
        assert_eq!(
            window.report(at(1), &stats),
            Quality {
                ms: Some(68),
                loss_tenths: Some(30)
            }
        );
        stats.path.sent_packets += 200;
        assert_eq!(window.report(at(30), &stats).loss_tenths, Some(10));
        assert_eq!(window.report(at(31), &stats).loss_tenths, Some(0));
        assert_eq!(window.report(at(62), &stats).loss_tenths, None);
    }

    #[test]
    fn probes_counter_resets_and_reconnects_do_not_create_loss_samples() {
        let mut path = quinn::PathStats::default();
        let now = Instant::now();
        let mut window = LossWindow::default();
        assert_eq!(window.sample(now, &path), None);
        path.sent_packets = 4;
        path.sent_plpmtud_probes = 4;
        assert_eq!(window.sample(now, &path), None);
        path.sent_packets += 1;
        path.lost_packets = 2;
        assert_eq!(window.sample(now, &path), Some(1000));
        assert_eq!(LossWindow::default().sample(now, &path), None);
        assert_eq!(window.sample(now, &quinn::PathStats::default()), None);
    }

    #[test]
    fn only_our_channel_changes_route_audio() -> Result<()> {
        let controls = Mutex::new(Controls::default());
        let apply = |change| update_audio(&change, 7, &controls);
        let route = || {
            let ctl = controls.lock().unwrap();
            (ctl.room, ctl.bitrate, ctl.capture_epoch)
        };
        apply(Change::Moved {
            id: 7,
            room: 3,
            bitrate: 64,
        })?;
        apply(Change::Moved {
            id: 8,
            room: 4,
            bitrate: 16,
        })?;
        apply(Change::RoomDeleted(4))?;
        assert_eq!(route(), (3, 64, 1));
        apply(Change::RoomSaved(Room {
            id: 3,
            parent: None,
            bitrate: 192,
            limit: 0,
            locked: false,
            name: "test".into(),
            topic: String::new(),
        }))?;
        assert_eq!(route(), (3, 192, 1));
        assert!(
            apply(Change::Moved {
                id: 7,
                room: 2,
                bitrate: 32
            })
            .is_err()
        );
        assert_eq!(route(), (3, 192, 1));
        apply(Change::RoomDeleted(3))?;
        assert_eq!(route(), (WAITING, 0, 2));
        Ok(())
    }

    fn waiting_state() -> State {
        let mut state = State::default();
        state.users.push(User {
            avatar: None,
            id: 1,
            name: "Alice".into(),
            room: WAITING,
            identity: "a".repeat(32),
            ip: None,
            muted: false,
            deaf: false,
            admin: false,
        });
        state
    }

    #[test]
    fn snapshot_rejects_invalid_rates_even_while_waiting() {
        let mut state = waiting_state();
        state.rooms.push(Room {
            id: 1,
            parent: None,
            name: "test".into(),
            topic: String::new(),
            limit: 0,
            bitrate: DEFAULT_BITRATE,
            locked: false,
        });
        assert_eq!(
            channel_audio(&state, state.users[0].room).unwrap(),
            (WAITING, 0)
        );
        for rate in [8, 24, 32, 48, 96] {
            state.rooms[0].bitrate = rate;
            assert!(channel_audio(&state, state.users[0].room).is_err());
        }
        state.users[0].room = 1;
        for rate in BITRATES {
            state.rooms[0].bitrate = rate;
            assert_eq!(
                channel_audio(&state, state.users[0].room).unwrap(),
                (1, rate)
            );
        }
    }
}
