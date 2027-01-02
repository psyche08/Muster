//! Native confirmation and OS hardware callbacks for desktop Presence.
//! AppCore owns the candidate, challenge validation and proof verification.
use super::*;
#[cfg(any(target_os = "macos", windows))]
use muster_app_core::desktop_presence::Signing;
use muster_app_core::desktop_presence::{Problem, Status};
use std::time::Instant;
#[cfg(target_os = "macos")]
mod apple;
#[cfg(target_os = "macos")]
use apple as native;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(windows)]
use windows as native;

#[cfg(any(target_os = "macos", windows))]
fn supported() -> bool {
    native::supported()
}
#[cfg(not(any(target_os = "macos", windows)))]
fn supported() -> bool {
    false
}

const LIMIT: Duration = Duration::from_secs(30);

#[cfg(test)]
mod tests;

fn issue(problem: Problem) -> &'static str {
    match problem {
        Problem::UpdateDaemon => t(
            "No public key registered. Update musterd before registering a key here.",
            "尚未登记本机公钥。请先更新 musterd，再在此登记。",
        ),
        Problem::Missing => t(
            "Register this desktop's public key first.",
            "请先登记本机的 Presence 公钥。",
        ),
        Problem::NotEnrolled => t(
            "Ask an administrator to approve this key in Members.",
            "请管理员在「网络成员」中批准此公钥。",
        ),
        Problem::Changed => t(
            "The registered key changed. Refresh This device.",
            "登记的公钥已变更，请刷新「本机信息」。",
        ),
        Problem::Invalid => t(
            "The request or hardware signature is invalid.",
            "请求或硬件签名无效。",
        ),
        Problem::Cancelled => t(
            "Verification cancelled or expired. Check your hardware key before trying again.",
            "验证已取消或超时。请检查本机硬件密钥后重试。",
        ),
        Problem::Unavailable => t(
            "Could not verify the current key with musterd. Refresh before trying again.",
            "无法向 musterd 核实当前公钥。请刷新后再试。",
        ),
    }
}

fn unavailable() -> &'static str {
    if cfg!(target_os = "macos") {
        t(
            "Hardware signing needs a provisioned app with Muster key access. Use the signed Muster app.",
            "硬件签名需要获准访问 Muster 密钥的应用。请使用正式签名的 Muster。",
        )
    } else {
        t(
            "This build does not support hardware signing.",
            "当前版本不支持硬件签名。",
        )
    }
}

fn page(vm: &app::ViewModel) -> bool {
    vm.screen() == Screen::Settings
        && vm
            .settings_section
            .as_ref()
            .is_some_and(|s| s.section() == Section::ThisDevice)
}

#[derive(Default)]
pub(super) struct Panel {
    status: Option<Result<Status, Problem>>,
    query: Option<Task<()>>,
    pending: Option<Pending>,
}

#[derive(Clone)]
enum Operation {
    Register,
    Sign(u64, app::Authenticate),
}

impl Operation {
    fn reason(&self) -> &str {
        match self {
            Self::Register => t(
                "Register this computer’s hardware Presence key with musterd. A key will be created if needed. Only the public key is registered. Network approval is separate.",
                "向本机 musterd 登记硬件 Presence 公钥。若密钥不存在将创建一把。仅登记公钥，仍需管理员批准。",
            ),
            Self::Sign(_, auth) => &auth.reason,
        }
    }
}

struct Pending {
    op: Operation,
    started: Instant,
    _deadline: Task<()>,
    worker: Option<Task<()>>,
}

impl Desktop {
    pub(super) fn sync_presence(&mut self, vm: &app::ViewModel, cx: &mut Context<Self>) {
        if !page(vm) {
            self.presence.query = None;
            self.presence.status = None;
        } else if !page(&self.vm) || vm.settings_section != self.vm.settings_section {
            self.read_presence(cx);
        }
    }

    fn read_presence(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self
            .connection
            .as_ref()
            .and_then(|c| c.core().desktop_presence())
        else {
            return;
        };
        self.presence.status = None;
        self.presence.query = Some(cx.spawn(async move |weak, cx| {
            let status = service.status().await;
            let _ = weak.update(cx, |d, cx| {
                d.presence.status = Some(status);
                d.presence.query = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn presence_card(&self, cx: &Context<Self>) -> Div {
        let mut content = settings::card().child(
            row()
                .py_1()
                .child(
                    title(t(
                        "Hardware verification · Presence",
                        "硬件身份验证 · Presence",
                    ))
                    .flex_1(),
                )
                .child(
                    Button::new("presence-refresh")
                        .ghost()
                        .label(t("Refresh", "刷新"))
                        .disabled(self.presence.query.is_some())
                        .on_click(cx.listener(|d, _, _, cx| d.read_presence(cx))),
                ),
        );
        content = match &self.presence.status {
            None => content.child(subtle(t("Checking with musterd…", "正在向 musterd 查询…"))),
            Some(Err(problem)) => content.child(subtle(issue(*problem))),
            Some(Ok(Status::MissingOnOlderDaemon)) => {
                content.child(subtle(issue(Problem::UpdateDaemon)))
            }
            Some(Ok(Status::Missing)) => content.child(
                row()
                    .child(subtle(t("No public key registered", "尚未登记本机公钥")).flex_1())
                    .when(supported(), |r| {
                        r.child(
                            Button::new("presence-register")
                                .label(t("Register key", "登记公钥"))
                                .on_click(cx.listener(|d, _, w, cx| {
                                    d.review_presence(Operation::Register, w, cx)
                                })),
                        )
                    }),
            ),
            Some(Ok(Status::Registered(fp))) => content
                .child(t(
                    "Registered · Awaiting approval",
                    "公钥已登记 · 等待管理员批准",
                ))
                .child(subtle(fp.clone()))
                .child(subtle(issue(Problem::NotEnrolled))),
            Some(Ok(Status::Enrolled(fp))) => content
                .child(t(
                    "Registered · Approved by the network",
                    "公钥已登记 · 网络已批准",
                ))
                .child(subtle(fp.clone())),
        };
        content.child(subtle(if supported() {
            t("Signing requires this computer’s matching hardware key and a system prompt for each request.",
                "每次签名都需要本机有匹配的硬件密钥，并通过系统验证。")
        } else {unavailable()}))
    }

    pub(super) fn authenticate(
        &mut self,
        id: u64,
        auth: app::Authenticate,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_presence(Operation::Sign(id, auth), w, cx);
    }

    fn review_presence(&mut self, op: Operation, w: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.connection.as_ref() else {
            return;
        };
        let error = if !supported() {
            Some(unavailable())
        } else if !self.ready
            || self.fault.is_some()
            || client.closed()
            || !w.is_window_active()
            || self.presence.pending.is_some()
            || op.reason().trim().is_empty()
        {
            Some(issue(Problem::Cancelled))
        } else {
            None
        };
        if let Some(error) = error {
            if let Operation::Sign(id, _) = op {
                client.answer(id, Some(error))
            }
            self.notice = Some(error.into());
            cx.notify();
            return;
        }
        self.show_presence_review(op, w, cx);
    }

    fn show_presence_review(&mut self, op: Operation, w: &mut Window, cx: &mut Context<Self>) {
        let deadline = cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(LIMIT).await;
            let _ = weak.update(cx, |d, cx| {
                d.cancel_presence();
                cx.notify();
            });
        });
        self.presence.pending = Some(Pending {
            op,
            started: Instant::now(),
            _deadline: deadline,
            worker: None,
        });
        self.review_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn cancel_presence(&mut self) {
        if let Some(pending) = self.presence.pending.take() {
            if let Operation::Sign(id, _) = pending.op
                && let Some(client) = &self.connection
            {
                client.answer(id, Some(issue(Problem::Cancelled)));
            }
            self.notice = Some(issue(Problem::Cancelled).into());
        }
    }

    pub(super) fn blur_presence(&mut self) {
        if self
            .presence
            .pending
            .as_ref()
            .is_some_and(|p| p.worker.is_none())
        {
            self.cancel_presence();
        }
    }

    pub(super) fn presence_review(&self, cx: &Context<Self>) -> Option<Div> {
        let request = self.presence.pending.as_ref()?;
        let busy = request.worker.is_some() || request.started.elapsed() >= LIMIT;
        Some(
            col()
                .size_full()
                .items_end()
                .p_5()
                .bg(rgb(0xf4f8f7))
                .capture_key_down(cx.listener(|d, event: &KeyDownEvent, w, cx| {
                    if matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                        d.cancel_presence();
                        w.prevent_default();
                        cx.notify();
                    }
                    cx.stop_propagation();
                }))
                .child(
                    settings::card()
                        .max_w(px(460.))
                        .p_5()
                        .gap_3()
                        .child(title(t("Verify your identity", "验证本机身份")))
                        .child(request.op.reason().to_string())
                        .child(subtle(if busy {
                            t("Waiting for the operating system…", "正在等待系统验证…")
                        } else {
                            t(
                                "Continue within 30 seconds. Return or Escape cancels.",
                                "请在 30 秒内继续，回车或 Esc 取消。",
                            )
                        }))
                        .child(
                            row()
                                .justify_end()
                                .child(
                                    Button::new("presence-cancel")
                                        .label(t("Cancel", "取消"))
                                        .on_click(cx.listener(|d, _, _, cx| {
                                            d.cancel_presence();
                                            cx.notify()
                                        })),
                                )
                                .when(!busy, |r| {
                                    r.child(
                                        Button::new("presence-continue")
                                            .primary()
                                            .label(t("Continue", "继续"))
                                            .on_click(cx.listener(|d, _, w, cx| {
                                                d.continue_presence(w, cx)
                                            })),
                                    )
                                }),
                        ),
                ),
        )
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    fn continue_presence(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.cancel_presence();
        cx.notify();
    }

    #[cfg(any(target_os = "macos", windows))]
    fn continue_presence(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.presence.pending.as_mut() else {
            return;
        };
        if request.worker.is_some() {
            return;
        }
        if !w.is_window_active() || request.started.elapsed() >= LIMIT {
            self.cancel_presence();
            cx.notify();
            return;
        }
        let Some(service) = self
            .connection
            .as_ref()
            .and_then(|c| c.core().desktop_presence())
        else {
            self.cancel_presence();
            cx.notify();
            return;
        };
        let op = request.op.clone();
        let start = request.started;
        request.worker = Some(cx.spawn_in(w, async move |weak, cx| {
            let result = async {
                let signing = match op {
                    Operation::Sign(_, auth) => Some(service.prepare(auth).await?),
                    Operation::Register => {
                        service.check_registration().await?;
                        None
                    }
                };
                let mut prompt = cx
                    .update(|w, _| {
                        if !w.is_window_active() || start.elapsed() >= LIMIT {
                            return None;
                        }
                        native::Prompt::start(w, signing.as_ref())
                    })
                    .ok()
                    .flatten()
                    .ok_or(Problem::Cancelled)?;
                let output = loop {
                    if start.elapsed() >= LIMIT {
                        return Err(Problem::Cancelled);
                    }
                    if let Some(result) = prompt.poll() {
                        break result.map_err(|_| Problem::Cancelled)?;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;
                };
                drop(prompt);
                match signing {
                    Some(s) => service.finish(s, output).await.map(Output::Signature),
                    None => service.register(output).await.map(Output::Registered),
                }
            }
            .await;
            let _ = weak.update(cx, |d, cx| d.complete_presence(start, result, cx));
        }));
        cx.notify();
    }

    #[cfg(any(target_os = "macos", windows))]
    fn complete_presence(
        &mut self,
        start: Instant,
        result: Result<Output, Problem>,
        cx: &mut Context<Self>,
    ) {
        if self
            .presence
            .pending
            .as_ref()
            .is_none_or(|p| p.started != start)
        {
            return;
        }
        if start.elapsed() >= LIMIT
            || self.fault.is_some()
            || self.connection.as_ref().is_none_or(Connection::closed)
        {
            self.cancel_presence();
        } else if let Some(p) = self.presence.pending.take() {
            let id = match p.op {
                Operation::Sign(id, _) => Some(id),
                _ => None,
            };
            self.notice = None;
            match (id, result) {
                (Some(id), Ok(Output::Signature(data))) => {
                    self.connection.as_ref().unwrap().core().effect_result(
                        id,
                        app::EffectResult {
                            ok: true,
                            data,
                            ..Default::default()
                        },
                    )
                }
                (None, Ok(Output::Registered(status))) => self.presence.status = Some(Ok(status)),
                (_, e) => {
                    let reason = issue(e.err().unwrap_or(Problem::Invalid));
                    if let Some(id) = id {
                        self.connection.as_ref().unwrap().answer(id, Some(reason))
                    }
                    self.notice = Some(reason.into());
                }
            }
        }
        cx.notify();
    }
}

#[cfg(any(target_os = "macos", windows))]
enum Output {
    Signature(Vec<u8>),
    Registered(Status),
}
