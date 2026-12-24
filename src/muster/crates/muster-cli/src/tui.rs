//! Local server dashboard (ADR 0015). All operations are read-only.
use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use muster_proto::v1::{self, request::Req, response::Resp};
use muster_rpc::Client;
use rustix::termios::{self, OptionalActions, Termios};
use tokio::io::unix::AsyncFd;
use tokio::signal::unix::{SignalKind, signal};
use unicode_width::UnicodeWidthChar;

pub(super) const SYSTEM: &str = "/var/lib/muster/musterd.sock";

pub(super) fn interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

struct Terminal {
    tty: AsyncFd<File>,
    saved: Termios,
}

impl Terminal {
    fn enter() -> Result<Self> {
        let file = OpenOptions::new().read(true).open("/dev/tty")?;
        rustix::fs::fcntl_setfl(&file, rustix::fs::OFlags::NONBLOCK)?;
        let saved = termios::tcgetattr(&file)?;
        let tty = AsyncFd::new(file)?;
        let mut raw = saved.clone();
        raw.make_raw();
        termios::tcsetattr(tty.get_ref(), OptionalActions::Now, &raw)?;
        let terminal = Self { tty, saved };
        let mut out = io::stdout().lock();
        write!(out, "\x1b[?1049h\x1b[?25l")?;
        out.flush()?;
        Ok(terminal)
    }

    async fn input(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let mut ready = self.tty.readable().await?;
            if let Ok(n) = ready.try_io(|fd| fd.get_ref().read(buf)) {
                return n;
            }
        }
    }

    fn draw(&self, screen: &Screen) -> Result<()> {
        let size = termios::tcgetwinsize(self.tty.get_ref())?;
        let frame = screen.render(size.ws_col as usize, size.ws_row as usize);
        let mut out = io::stdout().lock();
        write!(out, "\x1b[H{frame}\x1b[J")?;
        out.flush()?;
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(self.tty.get_ref(), OptionalActions::Now, &self.saved);
        let mut out = io::stdout().lock();
        let _ = write!(out, "\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = out.flush();
    }
}

struct Snapshot {
    device: v1::DeviceInfo,
    network: v1::NetworkStatus,
}

async fn read(path: &Path) -> Result<Snapshot> {
    let socket = muster_local::connect(path)
        .await
        .with_context(|| format!("musterd at {}", path.display()))?;
    let client = Client::new(socket);
    let Resp::DeviceInfo(device) = client.call(Req::DeviceInfo(Default::default())).await? else {
        anyhow::bail!("Unexpected device response");
    };
    let Resp::NetworkStatus(network) = client.call(Req::NetworkStatus(Default::default())).await?
    else {
        anyhow::bail!("Unexpected network response");
    };
    ensure!(
        device.device_id == network.self_id,
        "Device changed during refresh"
    );
    Ok(Snapshot { device, network })
}

#[derive(Default, PartialEq)]
enum Page {
    #[default]
    Members,
    Member,
    Local,
}

#[derive(Default)]
struct Screen {
    data: Option<Snapshot>,
    error: String,
    selected: usize,
    page: Page,
}

// Never copy device-supplied control sequences to an operator's terminal.
fn clip(s: &str, width: usize) -> String {
    let mut left = width;
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take_while(|c| {
            let n = c.width().unwrap_or(0);
            if n > left {
                return false;
            }
            left -= n;
            true
        })
        .collect()
}

fn column(s: &str, width: usize) -> String {
    let mut text = clip(s, width);
    let used: usize = text.chars().filter_map(UnicodeWidthChar::width).sum();
    text.push_str(&" ".repeat(width - used));
    text
}

impl Screen {
    fn members(&self) -> &[v1::MemberView] {
        self.data.as_ref().map_or(&[], |d| &d.network.members)
    }

    fn update(&mut self, next: Result<Snapshot>) {
        let previous = self.members().get(self.selected).map(|m| &m.device_id);
        match next {
            Ok(snapshot) => {
                let index = snapshot
                    .network
                    .members
                    .iter()
                    .position(|m| Some(&m.device_id) == previous);
                if index.is_none() && self.page == Page::Member {
                    self.page = Page::Members;
                }
                self.selected = index.unwrap_or(0);
                self.data = Some(snapshot);
                self.error.clear();
            }
            Err(e) => {
                self.error = format!("{e:#}");
                self.data = None;
                self.page = Page::Members;
                self.selected = 0;
            }
        }
    }

    fn key(&mut self, key: u8) {
        match key {
            b'\t' => {
                self.page = if self.page == Page::Local {
                    Page::Members
                } else {
                    Page::Local
                }
            }
            b'\r' | b'\n' => {
                self.page = if self.page == Page::Members && !self.members().is_empty() {
                    Page::Member
                } else {
                    Page::Members
                }
            }
            b'k' | b'A' if self.page != Page::Local => {
                self.selected = self.selected.saturating_sub(1)
            }
            b'j' | b'B' if self.page != Page::Local => {
                self.selected = (self.selected + 1).min(self.members().len().saturating_sub(1))
            }
            _ => {}
        }
    }

    fn render(&self, cols: usize, rows: usize) -> String {
        let width = cols.saturating_sub(1).min(240);
        let rows = rows.min(1000);
        if rows < 10 || cols < 54 {
            return clip("Muster | Resize to 54x10 or larger | q quit", width);
        }
        let mut lines = vec![];
        let mut line = |style: &str, text: String| {
            lines.push(format!("\x1b[{style}m{}\x1b[0m\x1b[K", clip(&text, width)));
        };
        if let Some(data) = &self.data {
            let d = &data.device;
            let n = &data.network;
            line(
                "1;36",
                format!(
                    " MUSTER   {}   /   {}   /   {}",
                    d.name, d.kind, d.key_label
                ),
            );
            let network = if n.has_network {
                format!("{}  {}", n.name, n.vnet_cidr)
            } else {
                "Not paired".into()
            };
            line(
                "0",
                format!(" {}    Relay {}    {}", network, n.relay, n.access_mode),
            );
            match self.page {
                Page::Local => {
                    line("1;36", " Local device".into());
                    line("0", format!(" Fingerprint   {}", d.fingerprint));
                    line(
                        "0",
                        format!(" Build         {}  {}  {}", d.platform, d.version, d.commit),
                    );
                    if let Some(state) = &d.state {
                        line(
                            "0",
                            format!(
                                " VNet          {}  {}",
                                state.vip,
                                if state.vnet_up { "up" } else { "down" }
                            ),
                        );
                        line(
                            "0",
                            format!(
                                " Uptime        {}h {}m",
                                state.uptime_secs / 3600,
                                state.uptime_secs / 60 % 60
                            ),
                        );
                    }
                    line("0", format!(" Services      {}", d.services.join(", ")));
                }
                Page::Member => {
                    if let Some(m) = self.members().get(self.selected) {
                        line(
                            "1;36",
                            format!(
                                " Member {}/{}    {}",
                                self.selected + 1,
                                n.members.len(),
                                m.name
                            ),
                        );
                        line("0", format!(" Role          {}  /  {}", m.kind, m.role));
                        line("0", format!(" Fingerprint   {}", m.fingerprint));
                        line("0", format!(" Virtual IP    {}", m.vip));
                        line(
                            "0",
                            format!(
                                " Link          {}",
                                if m.is_self { "local" } else { &m.link }
                            ),
                        );
                        line("0", format!(" Build         {}  {}", m.version, m.commit));
                    }
                }
                Page::Members => {
                    let count = n.members.len();
                    let height = rows - 5;
                    let start = self
                        .selected
                        .saturating_sub(height / 2)
                        .min(count.saturating_sub(height));
                    let name_width = (width - 38).min(32);
                    line(
                        "1;36",
                        format!(
                            "   {}  {:8} {:15} Link",
                            column(&format!("Devices ({count})"), name_width),
                            "Role",
                            "Virtual IP"
                        ),
                    );
                    if count == 0 {
                        line("0", " No members. Use the join command to pair.".into());
                    }
                    for (i, m) in n.members.iter().enumerate().skip(start).take(height) {
                        let (marker, style) = if self.selected == i {
                            (">", "7")
                        } else {
                            (" ", "0")
                        };
                        let link = if m.is_self { "local" } else { &m.link };
                        line(
                            style,
                            format!(
                                " {marker} {}  {} {} {}",
                                column(&m.name, name_width),
                                column(&m.role, 8),
                                column(&m.vip, 15),
                                link
                            ),
                        );
                    }
                }
            }
        } else {
            line("1;36", " MUSTER   /   Local server".into());
            if self.error.is_empty() {
                line("0", " Connecting to musterd…".into());
            } else {
                line("1;33", format!(" {}", self.error));
                line("0", " Check service and socket access. Retrying…".into());
            }
        }
        while lines.len() < rows - 1 {
            lines.push("\x1b[K".into());
        }
        let keys = if width < 68 {
            " j/k move  Enter view  Tab local  r refresh  q quit"
        } else {
            " ↑↓ move   Enter details/back   Tab local   r refresh   q quit   3s"
        };
        lines.push(format!("\x1b[36m{}\x1b[0m\x1b[K", clip(keys, width)));
        lines.join("\r\n")
    }
}

pub(super) async fn run(socket: Option<PathBuf>) -> Result<()> {
    ensure!(interactive(), "muster tui needs an interactive terminal");
    let path = socket
        .or_else(|| {
            std::env::var_os("MUSTER_DIR").map(|s| muster_paths::socket_path(Path::new(&s)))
        })
        .unwrap_or_else(|| PathBuf::from(SYSTEM));
    if let Err(e) = path.try_exists() {
        if e.kind() == io::ErrorKind::PermissionDenied && path == Path::new(SYSTEM) {
            anyhow::bail!(
                "Private service socket. Sign in as the Muster service account or specify --socket PATH"
            );
        }
        return Err(e.into());
    }
    let mut resize = signal(SignalKind::window_change())?;
    let mut stop = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let term = Terminal::enter()?;
    let mut screen = Screen::default();
    let mut buf = [0u8; 64];
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Only one read at a time. Input and resize stay responsive on a slow daemon.
    let mut pending = true;
    tick.reset();
    let mut refresh = Box::pin(tokio::time::timeout(Duration::from_secs(2), read(&path)));
    term.draw(&screen)?;
    loop {
        tokio::select! {
            _ = stop.recv() => break,
            _ = interrupt.recv() => break,
            _ = hangup.recv() => break,
            _ = resize.recv() => {},
            n = term.input(&mut buf) => {
                let n = n?;
                if n == 0 || buf[..n].iter().any(|c| matches!(c, 3 | 4 | b'q' | b'Q')) {
                    break;
                }
                for key in &buf[..n] {
                    if *key == b'r' {tick.reset_immediately();}
                    else {screen.key(*key);}
                }
            }
            _ = tick.tick(), if !pending => {
                refresh = Box::pin(tokio::time::timeout(Duration::from_secs(2),read(&path)));
                pending = true;
                continue;
            }
            result = &mut refresh, if pending => {
                screen.update(result.unwrap_or_else(|_| Err(anyhow::anyhow!("musterd timed out"))));
                pending = false;
            }
        }
        term.draw(&screen)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(names: &[&str]) -> Snapshot {
        Snapshot {
            device: Default::default(),
            network: v1::NetworkStatus {
                has_network: !names.is_empty(),
                members: names
                    .iter()
                    .map(|name| v1::MemberView {
                        device_id: name.to_string(),
                        name: name.to_string(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn escapes_controls_and_respects_cell_width() {
        assert_eq!(clip("\x1b]0;\n\u{009b}\u{202e}abc", 6), "]0;abc");
        assert_eq!(column("中文", 3), "中 ");
        let mut screen = Screen::default();
        screen.update(Ok(snapshot(&["bad\x1b[5mname\n"])));
        let frame = screen.render(80, 24);
        assert!(!frame.contains("\x1b[5m"));
        assert_eq!(frame.lines().count(), 24);
        assert!(screen.render(40, 6).contains("Resize"));
    }

    #[test]
    fn selection_tracks_identity_after_refresh_and_clears_on_disconnect() {
        let mut screen = Screen::default();
        screen.update(Ok(snapshot(&["one", "two"])));
        screen.key(b'B');
        screen.key(b'\r');
        screen.update(Ok(snapshot(&["two", "one"])));
        assert_eq!(screen.selected, 0);
        assert!(screen.render(80, 20).contains("Member 1/2    two"));
        screen.update(Ok(snapshot(&["one"])));
        assert!(screen.page == Page::Members);
        screen.key(b'\t');
        assert!(screen.render(80, 20).contains("Local device"));
        screen.update(Err(anyhow::anyhow!("offline")));
        let frame = screen.render(80, 20);
        assert!(frame.contains("offline"));
        assert!(!frame.contains("one"));
    }

    #[test]
    fn scrolls_to_last_row_and_handles_empty_network() {
        let mut screen = Screen::default();
        screen.update(Ok(snapshot(&["a", "b", "c", "d", "e", "f", "last"])));
        for _ in 0..10 {
            screen.key(b'j');
        }
        assert!(screen.render(55, 10).contains("last"));
        screen.update(Ok(snapshot(&[])));
        screen.key(b'j');
        screen.key(b'\r');
        assert!(screen.render(55, 10).contains("Not paired"));
    }
}
