//! The host-owned request scheduler. A plan, its credentials and its
//! cancellation token always come from the same saved revision.
use super::{Daemon, Error, Settings, failed, invalid, plan, transport};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use muster_llm::{
    route::{Breakers, Needs, Outcome, Target},
    wire::{self, Fault, Inspector, Protocol, Usage},
};
use muster_net::vnet::Vnet;
use muster_proto::v1::LlmUsageDay;
use muster_proto::v1::{LlmAttempt, LlmGateway, LlmInspection, LlmMember, LlmRoute};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

// Retain the upstream notice in host binaries, including headless builds.
#[used]
static CC_SWITCH_NOTICE: &str = muster_llm::CC_SWITCH_LICENSE;

const MAX_PENDING: usize = 256 * 1024;
const MAX_BODY: usize = 8 * 1024 * 1024;
const REQUEST_BUDGET: Duration = Duration::from_secs(600);

pub(crate) enum Answer {
    Json(Value),
    Events(mpsc::Receiver<io::Result<Bytes>>),
}

#[derive(Default, Debug)]
struct History {
    epoch: u64,
    attempts: VecDeque<LlmAttempt>,
    usage: std::collections::BTreeMap<chrono::NaiveDate, LlmUsageDay>,
}
impl History {
    fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.attempts.clear();
        self.usage.clear();
    }
    fn trim(&mut self) -> chrono::NaiveDate {
        let today = chrono::Utc::now().date_naive();
        self.usage
            .retain(|date, _| *date <= today && (today - *date).num_days() < 7);
        today
    }
    fn append(&mut self, a: LlmAttempt, first: bool) {
        let date = self.trim();
        let d = self.usage.entry(date).or_insert_with(|| LlmUsageDay {
            date: date.to_string(),
            ..Default::default()
        });
        d.requests += u64::from(first);
        d.attempts += 1;
        d.input = d.input.saturating_add(a.input.unwrap_or(0));
        d.output = d.output.saturating_add(a.output.unwrap_or(0));
        d.unreported += u64::from(a.input.is_none() || a.output.is_none());
        if self.attempts.len() >= 500 {
            self.attempts.pop_front();
        }
        self.attempts.push_back(a);
    }
}

pub(crate) struct Engine {
    current: Mutex<Arc<Generation>>,
    recent: Arc<Mutex<History>>,
    capacity: Arc<Semaphore>,
    queue: Arc<Semaphore>,
}
impl Default for Engine {
    fn default() -> Self {
        Self {
            current: Default::default(),
            recent: Default::default(),
            capacity: Arc::new(Semaphore::new(16)),
            queue: Arc::new(Semaphore::new(32)),
        }
    }
}

#[derive(Default)]
struct Generation {
    cancel: CancellationToken,
    breakers: Breakers,
    slots: Mutex<HashMap<String, Arc<Semaphore>>>,
}

impl Engine {
    pub(super) fn invalidate(&self, clear: bool) {
        let old = std::mem::take(&mut *self.current.lock().unwrap());
        old.cancel.cancel();
        if clear {
            self.recent.lock().unwrap().clear();
        }
    }
    pub(super) fn clear_diagnostics(&self) {
        self.recent.lock().unwrap().clear();
    }
    pub(super) fn inspect(&self, daemon: &Daemon, c: &super::LlmConfig) -> LlmInspection {
        let mut result = LlmInspection {
            adapters: super::provider::catalog(),
            ..Default::default()
        };
        if let Some(s) = daemon.agent().and_then(|a| a.cli_source().ok()) {
            (result.retired_sessions, result.managed_sessions) = s.runtime().route_counts();
        }
        (result.retired_routes, result.retired_pins) = daemon.multica.retired_counts();
        result.retired_endpoints = c
            .gateways
            .iter()
            .filter(|g| super::retired(&g.base_url))
            .count() as u32
            + u32::from(crate::ax_agent::stored(daemon).is_ok_and(|s| super::retired(&s.base_url)));
        result.retired_routes += c
            .routes
            .iter()
            .filter(|r| {
                r.members.iter().any(|m| {
                    c.gateways
                        .iter()
                        .any(|g| g.id == m.gateway && super::retired(&g.base_url))
                })
            })
            .count() as u32;
        #[cfg(target_os = "macos")]
        {
            let s = daemon.network_status();
            result.devices = s
                .members
                .into_iter()
                .filter(|m| !m.is_self && !m.vip.is_empty())
                .map(|m| muster_proto::v1::LlmDeviceOption {
                    network: s.network_id.clone(),
                    device: m.device_id,
                    label: m.name,
                })
                .collect();
        }

        {
            let mut history = self.recent.lock().unwrap();
            history.trim();
            result.attempts = history.attempts.iter().rev().cloned().collect();
            result.usage = history.usage.values().rev().cloned().collect();
        }
        let generation = self.current.lock().unwrap().clone();
        for route in &c.routes {
            for member in &route.members {
                if let Ok(wire) = plan::protocol(&member.protocol) {
                    let t = target(member, wire);
                    let cooling = generation.breakers.cooling(&t, Instant::now());
                    let Some(provider) = c.gateways.iter().find(|g| g.id == member.gateway) else {
                        continue;
                    };
                    let state = if provider.disabled {
                        "disabled"
                    } else if !provider.adapter.is_empty()
                        && !result
                            .adapters
                            .iter()
                            .any(|a| a.binding == provider.adapter)
                    {
                        "unavailable"
                    } else if cooling {
                        "cooldown"
                    } else if provider
                        .device
                        .as_ref()
                        .is_some_and(|d| !transport::available(&super::network(daemon), d))
                    {
                        "offline"
                    } else {
                        "ready"
                    };
                    let scope = if !provider.adapter.is_empty() {
                        "external adapter"
                    } else if plan::bridge(provider) {
                        "external bridge"
                    } else if plan::external(provider) {
                        "HTTPS"
                    } else if provider.device.is_some() {
                        "VNet"
                    } else {
                        "loopback"
                    };
                    result.preview.push(format!(
                        "{} · {} · {} · {} · {scope} · {state}",
                        route.name, provider.name, member.model, member.protocol
                    ));
                }
            }
        }
        result
    }
    pub(super) fn session(
        &self,
        settings: Arc<Settings>,
        vnet: Weak<Vnet>,
        id: &str,
        alias: &str,
    ) -> Result<Session, Error> {
        let route = plan::selected(&settings.config, id)
            .ok_or_else(invalid)?
            .clone();
        let generation = self.current.lock().unwrap().clone();
        Ok(Session {
            settings,
            route,
            alias: alias.into(),
            vnet,
            stop: generation.cancel.child_token(),
            controller: None,
            generation,
            recent: self.recent.clone(),
            capacity: self.capacity.clone(),
            queue: self.queue.clone(),
            affinity: Default::default(),
            durable: None,
            serial: Arc::new(Semaphore::new(1)),
        })
    }
}

#[derive(Clone)]
pub(crate) struct Session {
    settings: Arc<Settings>,
    route: LlmRoute,
    controller: Option<(Weak<Daemon>, String, String)>,
    pub(crate) alias: String,
    vnet: Weak<Vnet>,
    stop: CancellationToken,
    generation: Arc<Generation>,
    capacity: Arc<Semaphore>,
    queue: Arc<Semaphore>,
    recent: Arc<Mutex<History>>,
    affinity: Arc<Mutex<Option<usize>>>,
    durable: Option<super::managed::Affinity>,
    serial: Arc<Semaphore>,
}

fn target(m: &LlmMember, wire: Protocol) -> Target {
    Target {
        provider: m.gateway.clone(),
        model: m.model.clone(),
        wire,
    }
}
fn media(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(media),
        Value::Object(o) => {
            matches!(
                v["type"].as_str(),
                Some("image" | "image_url" | "input_image")
            ) || o.values().any(media)
        }
        _ => false,
    }
}
fn ms(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

struct Record {
    epoch: u64,
    first: bool,
    history: Arc<Mutex<History>>,
    start: Instant,
    item: LlmAttempt,
}
impl Record {
    fn result(&mut self, value: &str) {
        self.item.result = value.into();
    }
    fn usage(&mut self, u: Usage) {
        self.item.input = u.input;
        self.item.output = u.output;
        self.item.cached = u.cached;
    }
}
impl Drop for Record {
    fn drop(&mut self) {
        self.item.elapsed_ms = ms(self.start);
        if self.item.result.is_empty() {
            self.item.result = "cancelled".into();
        }
        let mut history = self.history.lock().unwrap();
        if history.epoch == self.epoch {
            history.append(std::mem::take(&mut self.item), self.first);
        }
    }
}

enum Failure {
    Stop,
    Retry(Outcome),
    Incompatible,
}
impl From<Fault> for Failure {
    fn from(f: Fault) -> Self {
        match f {
            Fault::Refused => Self::Stop,
            _ => Self::Retry(Outcome::Transient),
        }
    }
}
fn transient<T>(_: T) -> Failure {
    Failure::Retry(Outcome::Transient)
}

enum Prepared {
    Document(Value),
    Stream(Box<Pending>),
}
enum Upstream {
    Http(reqwest::Response),
    Adapter(super::provider::Output),
}
impl Upstream {
    async fn chunk(&mut self) -> Result<Option<Bytes>, Failure> {
        match self {
            Self::Http(r) => r.chunk().await.map_err(transient),
            Self::Adapter(r) => tokio::time::timeout(Duration::from_secs(300), r.chunk())
                .await
                .map_err(|_| Failure::Stop)?
                .map_err(|_| Failure::Stop),
        }
    }
}
struct Pending {
    head: Vec<Bytes>,
    response: Upstream,
    inspect: Inspector,
    adapter: wire::Reply,
    link: Option<transport::Link>,
}

impl Session {
    /// The AX session registry is the revocation owner. It drops this
    /// lease under the settings lock only when its binding changes.
    pub(super) fn for_ax(mut self) -> Self {
        self.stop = CancellationToken::new();
        self
    }

    pub(super) fn restore(&mut self, store: super::managed::Affinity) -> Result<(), Error> {
        let prior = store.load()?;
        if prior.is_some_and(|i| i >= self.route.members.len()) {
            return Err(invalid());
        }
        *self.affinity.lock().unwrap() = prior;
        self.durable = Some(store);
        Ok(())
    }
    pub(super) fn for_cli(mut self, d: Weak<Daemon>, agent: String, caller: String) -> Self {
        self.controller = Some((d, agent, caller));
        self.stop = CancellationToken::new();
        self
    }
    pub(crate) fn authorized(&self) -> bool {
        if self.stop.is_cancelled() {
            return false;
        }
        let ok = self
            .controller
            .as_ref()
            .is_none_or(|(weak, agent, caller)| {
                weak.upgrade()
                    .is_some_and(|d| crate::handler::gateway_authorized(&d, agent, caller))
            });
        if !ok {
            self.cancel();
        }
        ok
    }
    pub(crate) fn cancel(&self) {
        self.stop.cancel();
    }
    pub(crate) fn contains_key(&self, text: &str) -> bool {
        self.settings
            .keys
            .values()
            .any(|key| key.len() >= 8 && text.contains(key))
    }

    pub(crate) async fn send(&self, protocol: Protocol, body: Value) -> Result<Answer, Error> {
        tokio::select! {
            biased;
            _=self.stop.cancelled()=>Err(failed()),
            result=tokio::time::timeout(REQUEST_BUDGET,self.dispatch(protocol,body))=>result.map_err(|_|failed())?,
        }
    }

    async fn dispatch(&self, protocol: Protocol, body: Value) -> Result<Answer, Error> {
        let start = Instant::now();
        let waiting = self
            .queue
            .clone()
            .try_acquire_owned()
            .map_err(|_| failed())?;
        // Keep one turn on the wire per lease until the stream ends.
        let turn = self
            .serial
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| failed())?;
        let concurrent = self
            .capacity
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| failed())?;
        drop(waiting);
        let request_id = rand::random();
        let epoch = self.recent.lock().unwrap().epoch;
        let mut first = true;
        let preferred = *self.affinity.lock().unwrap();
        // Tool results must reach only the member that started this chain.
        // An opaque continuation is not portable across requests or leases.
        if !body["previous_response_id"].is_null() {
            return Err(invalid());
        }
        let tools = body["tools"].as_array().is_some_and(|a| !a.is_empty());
        // Follow-up translation review must judge the actual generating
        // model. An unavailable reviewer leaves the draft unsent.
        let stateful = (protocol == Protocol::Chat && preferred.is_some())
            || has_state(&body["messages"])
            || has_state(&body["input"]);
        if stateful && preferred.is_none() {
            return Err(failed());
        }
        let needs = Needs {
            wire: protocol,
            tools,
            images: media(&body["messages"]) || media(&body["input"]),
            allow_external: self.route.allow_external,
            pinned: preferred.filter(|_| stateful),
        };
        let mut order = (0..self.route.members.len()).collect::<Vec<_>>();
        order.sort_by_key(|i| Some(*i) != preferred);
        for index in order {
            let m = &self.route.members[index];
            let g = self
                .settings
                .config
                .gateways
                .iter()
                .find(|g| g.id == m.gateway)
                .ok_or_else(invalid)?;
            if g.disabled {
                continue;
            }
            let candidate = plan::candidate(g, m)?;
            if needs.eligible(index, candidate).is_err() {
                continue;
            }
            let slots = self
                .generation
                .slots
                .lock()
                .unwrap()
                .entry(g.id.clone())
                .or_insert_with(|| Arc::new(Semaphore::new(4)))
                .clone();
            let slot = slots.acquire_owned().await.map_err(|_| failed())?;
            let Ok(permit) = self
                .generation
                .breakers
                .attempt(target(m, candidate.wire), Instant::now())
            else {
                continue;
            };
            if self.stop.is_cancelled() {
                return Err(failed());
            }
            let mut record = Record {
                epoch,
                first: std::mem::take(&mut first),
                history: self.recent.clone(),
                start: Instant::now(),
                item: LlmAttempt {
                    route: self.route.name.clone(),
                    provider: g.name.clone(),
                    model: m.model.clone(),
                    protocol: m.protocol.clone(),
                    request_id,
                    queued_ms: ms(start),
                    ..Default::default()
                },
            };
            let wait = Duration::from_secs(self.route.first_content_seconds as u64);
            let attempt = self.attempt(g, m, protocol, &body, &mut record);
            let result = tokio::time::timeout(wait, attempt)
                .await
                .unwrap_or_else(|_| {
                    record.item.result = "timeout".into();
                    Err(Failure::Retry(Outcome::Transient))
                });
            match result {
                Err(Failure::Incompatible) => {
                    record.item.result = "unsupported".into();
                    continue;
                }
                Err(Failure::Stop) => {
                    if record.item.result.is_empty() {
                        record.result("refused");
                    }
                    return Err(invalid());
                }
                Err(Failure::Retry(why)) => {
                    permit.finish(why, Instant::now());
                    if record.item.result.is_empty() {
                        record.item.result = if matches!(why, Outcome::RateLimit(_)) {
                            "rate_limited"
                        } else {
                            "upstream_failed"
                        }
                        .into();
                    }
                    if has_server_tools(&body) {
                        return Err(failed());
                    }
                    continue;
                }
                Ok(reply) => {
                    if let Some(store) = &self.durable
                        && preferred != Some(index)
                    {
                        store.remember(index).await?;
                    }
                    *self.affinity.lock().unwrap() = Some(index);
                    record.item.first_content_ms = ms(record.start);
                    match reply {
                        Prepared::Document(v) => {
                            record.item.result = "ok".into();
                            permit.finish(Outcome::Success, Instant::now());
                            return Ok(Answer::Json(v));
                        }
                        Prepared::Stream(prepared) => {
                            // No route selection is possible past this point.
                            let (tx, rx) = mpsc::channel(4);
                            let stop = self.stop.clone();
                            tokio::spawn(async move {
                                let _slots = (slot, concurrent, turn);
                                tokio::select! {
                                    biased;
                                    _=stop.cancelled()=>{},
                                    _=tx.closed()=>{},
                                    result=tokio::time::timeout(REQUEST_BUDGET.saturating_sub(start.elapsed()),pump(prepared,&tx,&mut record))=>{
                                        if matches!(result, Ok(Ok(()))){
                                            record.result("ok");
                                            permit.finish(Outcome::Success,Instant::now());
                                        }else{
                                            record.result("interrupted");
                                            permit.finish(Outcome::Transient,Instant::now());
                                            let _=tokio::time::timeout(Duration::from_secs(1),tx.send(Err(io::Error::other("interrupted")))).await;
                                        }
                                    }
                                }
                            });
                            return Ok(Answer::Events(rx));
                        }
                    }
                }
            }
        }
        Err(failed())
    }

    async fn attempt(
        &self,
        g: &LlmGateway,
        m: &LlmMember,
        from: Protocol,
        body: &Value,
        record: &mut Record,
    ) -> Result<Prepared, Failure> {
        let to = plan::protocol(&m.protocol).map_err(|_| Failure::Stop)?;
        let (payload, adapter) =
            wire::prepare(from, to, body.clone(), &m.model, m.reasoning_content)
                .map_err(|_| Failure::Incompatible)?;
        let (req, link) = if g.adapter.is_empty() {
            let (req, link) = transport::request(
                &self.settings,
                g,
                &self.vnet,
                reqwest::Method::POST,
                to.path(),
            )
            .map_err(|_| Failure::Stop)?;
            (Some(req), link)
        } else {
            (None, None)
        };
        let guard = link.clone();
        let work = async {
            let mut res = if let Some(req) = req {
                let res = req
                    .header("content-type", "application/json")
                    .body(payload.to_string())
                    .send()
                    .await
                    .map_err(transient)?;
                if let Err(failure) = check_status(&res) {
                    record.result(match res.status().as_u16() {
                        401 | 403 => "authentication",
                        429 => "rate_limited",
                        408 => "timeout",
                        500..=599 => "server_error",
                        300..=399 => "redirect_blocked",
                        _ => "invalid_request",
                    });
                    return Err(failure);
                }
                Upstream::Http(res)
            } else {
                Upstream::Adapter(
                    super::provider::invoke(g, m, payload.to_string())
                        .await
                        .map_err(|_| Failure::Stop)?,
                )
            };
            let mut inspect = Inspector::new(to);
            if body["stream"] != true {
                let bytes = read_limited(
                    &mut res,
                    if from == Protocol::Chat {
                        1024 * 1024
                    } else {
                        MAX_BODY
                    },
                    record,
                )
                .await?;
                let v = serde_json::from_slice(&bytes).map_err(transient)?;
                inspect.document(&v)?;
                record.usage(inspect.usage);
                let reply = adapter.value(v).map_err(transient)?;
                return Ok(Prepared::Document(reply));
            }
            let mut size = 0;
            let mut head = vec![];
            while !inspect.content {
                let chunk = res.chunk().await?.ok_or_else(|| transient(()))?;
                if head.is_empty() {
                    record.item.first_byte_ms = ms(record.start);
                }
                size += chunk.len();
                if size > MAX_PENDING {
                    return Err(transient(()));
                }
                if let Err(fault) = inspect.push(&chunk) {
                    return Err(if inspect.content {
                        Failure::Stop
                    } else {
                        fault.into()
                    });
                }
                head.push(chunk);
            }
            Ok(Prepared::Stream(Box::new(Pending {
                head,
                response: res,
                inspect,
                adapter,
                link,
            })))
        };
        tokio::select! {biased;
            _=transport::revoked(&guard)=>Err(Failure::Stop),
            r=work=>r
        }
    }
}

fn check_status(res: &reqwest::Response) -> Result<(), Failure> {
    match res.status().as_u16() {
        200..=299 => Ok(()),
        429 => {
            let wait = res
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .map(Duration::from_secs);
            Err(Failure::Retry(Outcome::RateLimit(wait)))
        }
        408 | 500..=599 => Err(transient(())),
        _ => Err(Failure::Stop),
    }
}
async fn read_limited(
    res: &mut Upstream,
    limit: usize,
    record: &mut Record,
) -> Result<Vec<u8>, Failure> {
    let mut out = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        if out.is_empty() {
            record.item.first_byte_ms = ms(record.start);
        }
        if out.len() + chunk.len() > limit {
            return Err(transient(()));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
fn has_server_tools(v: &Value) -> bool {
    v["tools"].as_array().is_some_and(|a| {
        a.iter().any(|t| {
            !matches!(
                t["type"].as_str(),
                None | Some("function" | "custom" | "namespace" | "tool_search")
            )
        })
    })
}
fn has_state(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().any(has_state),
        Value::Object(o) => {
            matches!(
                v["type"].as_str(),
                Some(
                    "function_call_output"
                        | "custom_tool_call_output"
                        | "tool_result"
                        | "redacted_thinking"
                )
            ) || !v["signature"].is_null()
                || !v["encrypted_content"].is_null()
                || o.values().any(has_state)
        }
        _ => false,
    }
}

async fn pump(
    prepared: Box<Pending>,
    tx: &mpsc::Sender<io::Result<Bytes>>,
    record: &mut Record,
) -> Result<(), ()> {
    let Pending {
        head,
        response,
        inspect,
        adapter,
        link,
    } = *prepared;
    let stats = Arc::new(Mutex::new(inspect.usage));
    let seen = stats.clone();
    // Adapters may express upstream errors as protocol events. Track
    // the transport outcome separately so a terminal error cannot count
    // as a healthy success.
    let broken = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mark = broken.clone();
    let tail = stream::try_unfold(
        (response, inspect, 0usize),
        move |(mut r, mut i, mut total)| {
            let seen = seen.clone();
            async move {
                let bad = || io::Error::other("invalid upstream event");
                match r.chunk().await.map_err(|_| bad())? {
                    Some(chunk) => {
                        total += chunk.len();
                        if total > 32 * 1024 * 1024 {
                            return Err(bad());
                        }
                        i.push(&chunk).map_err(|_| bad())?;
                        *seen.lock().unwrap() = i.usage;
                        Ok(Some((chunk, (r, i, total))))
                    }
                    None => {
                        i.eof().map_err(|_| bad())?;
                        Ok(None)
                    }
                }
            }
        },
    );
    let tail = tail.inspect(move |r| {
        if r.is_err() {
            mark.store(true, std::sync::atomic::Ordering::Relaxed)
        }
    });
    let mut out = adapter.events(stream::iter(head.into_iter().map(Ok)).chain(tail));
    let relay = async {
        while let Some(bytes) = out.next().await {
            record.usage(*stats.lock().unwrap());
            tx.send(Ok(bytes.map_err(|_| ())?)).await.map_err(|_| ())?;
        }
        if broken.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(());
        }
        Ok(())
    };
    tokio::select! {biased;
        _=transport::revoked(&link)=>Err(()),
        r=relay=>r,
    }
}

impl Engine {
    pub(super) fn cancellation(&self) -> CancellationToken {
        self.current.lock().unwrap().cancel.child_token()
    }
}

pub(super) async fn discover(
    settings: &Settings,
    vnet: &Weak<Vnet>,
    id: &str,
) -> Result<Vec<String>, Error> {
    let g = settings
        .config
        .gateways
        .iter()
        .find(|g| g.id == id)
        .ok_or_else(invalid)?;
    if g.disabled {
        return Err(invalid());
    }
    if !g.adapter.is_empty() {
        return super::provider::models(g);
    }
    let (req, link) = transport::request(settings, g, vnet, reqwest::Method::GET, "/v1/models")?;
    let get = async {
        let mut res = req.send().await.map_err(|_| failed())?;
        if !res.status().is_success() {
            return Err(failed());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|_| failed())? {
            if bytes.len() + chunk.len() > 1024 * 1024 {
                return Err(failed());
            }
            bytes.extend_from_slice(&chunk);
        }
        let data: Value = serde_json::from_slice(&bytes).map_err(|_| failed())?;
        let mut ids = data["data"]
            .as_array()
            .ok_or_else(failed)?
            .iter()
            .filter_map(|m| m["id"].as_str())
            .filter(|id| !id.trim().is_empty() && !settings.keys.values().any(|k| id.contains(k)))
            .filter_map(|id| muster_agent::ax_agent::checked_model(id).ok())
            .take(512)
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        Ok(ids)
    };
    tokio::select! {biased; _=transport::revoked(&link)=>Err(failed()), r=get=>r}
}

impl Session {
    pub(crate) fn expiration(&self) -> CancellationToken {
        self.stop.clone()
    }
    pub(super) async fn probe(&self) -> Result<(), Error> {
        let protocol = plan::protocol(&self.route.members.first().ok_or_else(invalid)?.protocol)?;
        let prompt = "Reply with exactly MUSTER_OK";
        let mut body = match protocol {
            Protocol::Responses => json!({"input":prompt,"max_output_tokens":128}),
            _ => json!({"messages":[{"role":"user","content":prompt}],"max_tokens":128}),
        };
        body["model"] = json!(self.alias);
        body["stream"] = false.into();
        let Answer::Json(v) = self.send(protocol, body).await? else {
            return Err(failed());
        };
        let output = match protocol {
            Protocol::Chat => v["choices"][0]["message"]["content"].as_str(),
            Protocol::Messages => v["content"]
                .as_array()
                .and_then(|a| a.iter().find_map(|v| v["text"].as_str())),
            Protocol::Responses => v["output"]
                .as_array()
                .and_then(|a| a.iter().find_map(|v| v["content"][0]["text"].as_str())),
        };
        output
            .filter(|s| s.trim() == "MUSTER_OK")
            .map(|_| ())
            .ok_or_else(failed)
    }

    // count_tokens is never emulated from an unrelated tokenizer.
    pub(crate) async fn count(&self, mut body: Value) -> Result<Value, Error> {
        let preferred = *self.affinity.lock().unwrap();
        if has_state(&body["messages"]) && preferred.is_none() {
            return Err(invalid());
        }
        let idx = preferred.unwrap_or(0);
        let m = &self.route.members[idx];
        if m.protocol != "messages"
            || (media(&body) && !m.images)
            || (body["tools"].is_array() && !m.tools)
        {
            return Err(invalid());
        }
        let g = self
            .settings
            .config
            .gateways
            .iter()
            .find(|g| g.id == m.gateway)
            .ok_or_else(invalid)?;
        let (req, link) = transport::request(
            &self.settings,
            g,
            &self.vnet,
            reqwest::Method::POST,
            "/v1/messages/count_tokens",
        )?;
        body["model"] = json!(m.model);
        let get = async {
            let mut res = req
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .map_err(|_| failed())?;
            if !res.status().is_success() {
                return Err(failed());
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = res.chunk().await.map_err(|_| failed())? {
                if bytes.len() + chunk.len() > 16384 {
                    return Err(failed());
                }
                bytes.extend_from_slice(&chunk);
            }
            let data: Value = serde_json::from_slice(&bytes).map_err(|_| failed())?;
            Ok(json!({"input_tokens":data["input_tokens"].as_u64().ok_or_else(failed)?}))
        };
        tokio::select! {biased; _=self.stop.cancelled()=>Err(failed()),_=transport::revoked(&link)=>Err(failed()),r=tokio::time::timeout(Duration::from_secs(30),get)=>r.map_err(|_|failed())?}
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
mod cli;
