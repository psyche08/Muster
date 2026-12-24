// The conversation with one agent session or desktop chat. The core builds
// the timeline (messages, grouped tool activity, turn summaries) and owns
// every send and answer; this file draws them and collects the user's input.
// Options shown for an interaction are exactly what the provider offered
// (SECURITY I7).
import { MusterTextArea } from '../input/KeyboardFields';
import { common } from '@kit.AbilityKit';
import { fileIo, picker } from '@kit.CoreFileKit';
import { photoAccessHelper } from '@kit.MediaLibraryKit';
import { util } from '@kit.ArkTS';
import { WorkspaceLayout } from '../display/WorkspaceLayout';
import { MusterCore, ViewModel, uint64 } from '../core/MusterCore';
import { plain, str } from '../core/Strings';
import { muster as pb } from '../proto/muster';
import { ErrorLine, bytesText, capitalized } from './Workspace';
import { TerminalView } from './TerminalViews';
import { ChatMarkdown } from './Markdown';
import { ChatOptionsSheet } from './DesktopChatViews';
import { VoiceSetupSheet } from './VoiceSettings';
import { workingTitle } from './WorkingTitle';
import { BlockPresentation, blockPresentation, workingChildPresentation } from './BlockPresentation';

/** Voice settings before the core has read them. */
const NO_VOICE_STATUS: pb.v1.IVoiceInputStatus = pb.v1.VoiceInputStatus.create();

/**
 * "<day> HH:MM:SS" in local time: the month and day as the display language
 * writes them ("Mar 5", "3月5日"), then the clock after the last space.
 */
function stamp(unix: number): string {
  const d = new Date(unix * 1000);
  const two = (n: number): string => n.toString().padStart(2, '0');
  let day = `${d.getMonth() + 1}/${d.getDate()}`;
  try {
    const locale = str($r('app.string.core_locale'));
    day = new Intl.DateTimeFormat(locale === '' ? undefined : locale, { month: 'short', day: 'numeric' }).format(d)
      .replace(new RegExp('\\s', 'g'), '\u00a0');
  } catch (_) {}
  return `${day} ${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`;
}

function grouped(n: number): string {
  return Math.round(n).toString().replace(new RegExp('\\B(?=(\\d{3})+(?!\\d))', 'g'), ',');
}

/** The subtitle under a conversation's title: provider and device (both the core's). */
export function chatSubtitle(chat: pb.app.IChatView): string {
  return [chat.providerLabel ?? '', chat.session?.deviceName ?? ''].filter((s: string): boolean => s !== '').join(' · ');
}

@ComponentV2
export struct ChatView {
  @Param @Require core: MusterCore;
  @Param @Require vm: ViewModel;
  @Param layout: WorkspaceLayout = new WorkspaceLayout();
  @Local atLatest: boolean = true;
  /** Tab ids, not display text: contentTabLabel and activityTabLabel name them. */
  @Local contentTab: string = 'Conversation';
  @Local activityTab: string = 'Tracing';
  @Local reviewingCode: boolean = false;
  private scroller: Scroller = new Scroller();
  private shownCount: number = 0;
  private shownSession: string = '';

  private chat(): pb.app.IChatView { return this.vm.chat ?? pb.app.ChatView.create(); }

  private contentTabLabel(tab: string): Resource {
    if (tab === 'Activity') return $r('app.string.chat_tab_activity');
    if (tab === 'Terminal') return $r('app.string.terminal_title');
    return $r('app.string.chat_title');
  }

  private activityTabLabel(tab: string): Resource {
    if (tab === 'Subagents') return $r('app.string.chat_subagents');
    if (tab === 'Sessions') return $r('app.string.agents_sessions');
    return $r('app.string.chat_tab_tracing');
  }

  /** The cards under the transcript: the provider's questions and approvals, then queued messages. */
  private cards(): pb.v1.IPendingInteraction[] {
    return (this.chat().interactions ?? []).concat(this.chat().queue?.messages ?? []);
  }

  /**
   * Ending a side chat is permanent, so it asks first, with Cancel as the
   * default. The End carries the conversation key Rust issued when the
   * question opened, and Rust ends nothing once another conversation is on
   * screen (ADR 0019).
   */
  private confirmEndSideChat(): void {
    const key = this.chat().draft?.key ?? '';
    if (key === '') return;
    this.getUIContext().showAlertDialog({
      title: $r('app.string.chat_end_side_chat_title'),
      message: $r('app.string.chat_end_side_chat_message'),
      primaryButton: { value: $r('app.string.common_cancel'), defaultFocus: true, action: (): void => {} },
      secondaryButton: { value: $r('app.string.chat_end_side_chat'), fontColor: '#C62828',
        action: (): void => {
          if (this.vm.screen === pb.app.Screen.CHAT && this.chat().canEndSideChat === true &&
            (this.chat().draft?.key ?? '') === key) {
            this.core.endSideChat(key);
          }
        } },
    });
  }

  private sessionKey(): string {
    const session = this.chat().session ?? pb.v1.AgentSession.create();
    // A desktop chat keeps its draft when the core moves it to another Mac
    // (every Mac shows the same conversation).
    return session.mode === 'chat' ? `chat:${session.id}` : `${this.chat().deviceId}:${session.id}`;
  }

  // Follow new messages and cards while the reader is at the latest one.
  @Monitor('vm')
  followLatest(): void {
    this.reviewingCode = this.chat().codePreview != null;
    const key = this.sessionKey();
    const count = (this.chat().timeline ?? []).length + this.cards().length;
    if (key !== this.shownSession) {
      this.shownSession = key;
      this.contentTab = 'Conversation';
      this.atLatest = true;
    }
    if (count !== this.shownCount) {
      this.shownCount = count;
      if (this.atLatest) setTimeout((): void => { this.scroller.scrollEdge(Edge.Bottom); }, 0);
    }
  }

  aboutToAppear(): void {
    this.shownSession = this.sessionKey();
    this.shownCount = (this.chat().timeline ?? []).length + this.cards().length;
  }

  build() {
    Column() {
      if ((this.chat().session?.parentSessionId ?? '') !== '') {
        Button($r('app.string.chat_parent_session')).buttonStyle(ButtonStyleMode.TEXTUAL)
          .onClick((): void => { this.core.openAgent(this.chat().session?.parentSessionId ?? '', this.chat().deviceId ?? ''); })
      }
      Row() {
        Text(chatSubtitle(this.chat())).fontSize(12).opacity(0.65).padding({ top: 8, bottom: 8 }).layoutWeight(1).textAlign(TextAlign.Start)
        // Rust decides whether this session can start a side chat (/btw) or is
        // one that can end (ADR 0007).
        if (this.chat().canCreateSideChat === true) {
          Button($r('app.string.chat_side_chat')).buttonStyle(ButtonStyleMode.TEXTUAL).fontSize(13).height(32)
            .onClick((): void => { this.core.sideChat(); })
        } else if (this.chat().canEndSideChat === true) {
          Button($r('app.string.chat_end_side_chat')).buttonStyle(ButtonStyleMode.TEXTUAL).fontSize(13).height(32)
            .fontColor('#C62828')
            .onClick((): void => { this.confirmEndSideChat(); })
        }
      }
      .width('100%')
      Row() {
          ForEach(['Conversation', 'Activity', 'Terminal'], (tab: string): void => {
            Button(this.contentTabLabel(tab)).buttonStyle(ButtonStyleMode.TEXTUAL).layoutWeight(1)
              .backgroundColor(this.contentTab === tab ? $r('sys.color.comp_background_secondary') : Color.Transparent).borderRadius(12)
              .fontWeight(this.contentTab === tab ? FontWeight.Bold : FontWeight.Normal)
              .enabled(tab !== 'Terminal' || this.chat().terminal?.available === true)
              .onClick((): void => {
                if (tab !== this.contentTab) {
                  if (tab === 'Terminal') this.core.sessionTerminal(pb.app.SessionTerminalAction.Action.START);
                  else if (this.contentTab === 'Terminal') this.core.sessionTerminal(pb.app.SessionTerminalAction.Action.DETACH);
                  this.contentTab = tab;
                }
              })
          }, (tab: string): string => tab)
      }.width('100%').padding(6).backgroundColor($r('sys.color.comp_background_tertiary')).borderRadius(16)
      if (this.contentTab === 'Conversation') {
      Stack({ alignContent: Alignment.Bottom }) {
        List({ space: 14, scroller: this.scroller }) {
          if (this.chat().loading && (this.chat().messageCount ?? 0) === 0) {
            ListItem() {
              Row({ space: 8 }) {
                LoadingProgress().width(22).height(22)
                Text($r('app.string.chat_loading')).fontSize(14).opacity(0.7)
              }
            }
          }
          if ((this.chat().loadError ?? '') !== '') {
            ListItem() { ErrorLine(this.chat().loadError ?? '') }
          }
          if (!this.chat().loading && (this.chat().messageCount ?? 0) === 0 && (this.chat().loadError ?? '') === '') {
            ListItem() {
              Text(this.chat().session?.transcriptNotice || $r('app.string.chat_no_messages')).fontSize(14).opacity(0.7)
            }
          }
          if (this.chat().hasNewer) {
            ListItem() {
              Button($r('app.string.chat_load_newer')).enabled(!this.chat().loading)
                .onClick((): void => { this.core.agentLoadEarlier(false, false, true); })
            }
          }
          if (this.chat().hasEarlier) {
            ListItem() {
              Button($r('app.string.chat_load_earlier')).buttonStyle(ButtonStyleMode.TEXTUAL)
                .onClick((): void => { this.atLatest = false; this.core.agentLoadEarlier(); })
            }.width('100%')
          }
          ForEach(this.chat().timeline ?? [], (block: pb.app.IChatBlock): void => {
            ListItem() { this.blockView(block) }
          }, (block: pb.app.IChatBlock): string => block.id ?? '')
          if (!this.layout.flex) {
            ForEach(this.cards(), (interaction: pb.v1.IPendingInteraction): void => {
              ListItem() { this.interactionCard(interaction) }
            }, (interaction: pb.v1.IPendingInteraction): string => `interaction-${interaction.id}`)
          }
        }
        .width('100%').height('100%').padding({ left: 16, right: 16, top: 12, bottom: 12 })
        .edgeEffect(EdgeEffect.Spring)
        .onAppear((): void => { this.scroller.scrollEdge(Edge.Bottom); })
        .onDidScroll((): void => { this.atLatest = this.scroller.isAtEnd(); })
        if (!this.atLatest || this.chat().hasNewer) {
          Button({ type: ButtonType.Circle }) {
            SymbolGlyph($r('sys.symbol.arrow_up')).fontSize(18).rotate({ angle: 180 })
              .fontColor([$r('sys.color.font_primary')])
          }
          .width(38).height(38).margin({ bottom: 8 }).backgroundColor($r('sys.color.comp_background_tertiary'))
          .accessibilityText($r('app.string.chat_jump_latest'))
          .onClick((): void => { this.core.agentLoadEarlier(false, true); this.atLatest = true; this.scroller.scrollEdge(Edge.Bottom); })
        }
      }
      .height(this.layout.flex ? this.layout.readingHeight : undefined)
      .flexShrink(0).layoutWeight(this.layout.flex ? 0 : 1).width('100%').clip(true)
      Blank().height(this.layout.hingeHeight).flexShrink(0)
      Scroll() {
        Column({ space: 8 }) {
          if ((this.chat().lockedUseStatus ?? '') !== '') {
            Row({ space: 8 }) {
              LoadingProgress().width(18).height(18)
              Text(this.chat().lockedUseStatus ?? '').fontSize(12).layoutWeight(1)
              if (this.chat().canCancelLockedUse) {
                Button($r('app.string.common_cancel')).buttonStyle(ButtonStyleMode.TEXTUAL).fontSize(13)
                  .onClick((): void => { this.core.cancelLockedUse(); })
              }
            }
            .width('100%').padding({ left: 8, right: 8 })
          }
          // Rust names why this conversation takes no new message; the reason
          // replaces the composer. One composer per conversation: a new key
          // starts an empty draft.
          if ((this.chat().composerDisabledReason ?? '') !== '') {
            Text(this.chat().composerDisabledReason ?? '').fontSize(12).opacity(0.6).padding(12)
          } else {
            ForEach([this.sessionKey()], (key: string): void => {
              // Top and bottom: the keyboard is up from the start, below the crease.
              ChatComposer({ core: this.core, chat: this.chat(), stacked: this.layout.flex,
                voiceInput: this.vm.voiceInput ?? NO_VOICE_STATUS })
            }, (key: string): string => key)
          }
          if (this.layout.flex) {
            ForEach(this.cards(), (interaction: pb.v1.IPendingInteraction): void => {
              this.interactionCard(interaction)
            }, (interaction: pb.v1.IPendingInteraction): string => `interaction-${interaction.id}`)
          }
        }
        .width('100%').padding({ left: 12, right: 12, top: 8, bottom: 8 })
      }
      .width('100%').layoutWeight(this.layout.flex ? 1 : 0)
      .constraintSize({ maxHeight: this.layout.flex ? '100%' : '45%' })
      .align(Alignment.Top).edgeEffect(EdgeEffect.Spring)
      } else if (this.contentTab === 'Terminal') {
        this.runHistory()
        Text(this.chat().terminal?.cwd ?? '').fontSize(12).padding(8)
        Row({ space: 12 }) {
          Button($r('app.string.terminal_start')).enabled(!this.chat().terminal?.busy && !this.chat().terminal?.attached && this.chat().terminal?.available === true)
            .onClick((): void => { this.core.sessionTerminal(pb.app.SessionTerminalAction.Action.START); })
          Button($r('app.string.terminal_end')).enabled(this.chat().terminal?.canEnd === true)
            .onClick((): void => { this.core.sessionTerminal(pb.app.SessionTerminalAction.Action.END); })
          Button($r('app.string.terminal_restart')).enabled(this.chat().terminal?.canRestart === true)
            .onClick((): void => { this.core.sessionTerminal(pb.app.SessionTerminalAction.Action.RESTART); })
        }
        if (this.chat().terminal?.busy) { Text($r('app.string.terminal_starting')) }
        if (this.chat().terminal?.error) { Text(this.chat().terminal?.error ?? '').fontColor(Color.Red) }
        if (this.chat().terminal?.attached || this.vm.terminal?.ended) {
          TerminalView({ core: this.core, vm: this.vm, layout: this.layout, embedded: true })
        } else if (!this.chat().terminal?.busy) { Text($r('app.string.terminal_stopped')) }
      } else {
        Row() {
          ForEach(['Tracing', 'Subagents', 'Sessions'], (tab: string): void => {
            Button(this.activityTabLabel(tab)).buttonStyle(ButtonStyleMode.TEXTUAL).layoutWeight(1)
              .fontWeight(this.activityTab === tab ? FontWeight.Bold : FontWeight.Normal)
              .onClick((): void => { this.activityTab = tab; })
          })
        }.width('100%')
        List({ space: 12 }) {
          if (this.activityTab === 'Tracing') {
            ListItem() { Text($r('app.string.chat_trace_header')).fontSize(14) }
            if (this.chat().hasEarlier) {
              ListItem() {
                Button($r('app.string.chat_load_earlier_events')).onClick((): void => { this.core.agentLoadEarlier(); })
              }
            }
            if ((this.chat().trace ?? []).length === 0) { ListItem() { Text($r('app.string.chat_no_trace')) } }
            ForEach(this.chat().trace ?? [], (span: pb.app.ITraceSpan): void => {
              ListItem() { TraceEvent({ span: span }) }
            }, (span: pb.app.ITraceSpan): string => span.id ?? '')
          } else {
            if ((this.activityTab === 'Subagents' ? this.chat().session?.subagents ?? [] : this.chat().session?.subsessions ?? []).length === 0) {
              ListItem() {
                Text(this.activityTab === 'Subagents' ? $r('app.string.chat_no_subagents') : $r('app.string.agents_no_sessions'))
              }
            }
            ForEach(this.activityTab === 'Subagents' ? this.chat().session?.subagents ?? [] : this.chat().session?.subsessions ?? [], (child: pb.v1.IAgentSession): void => {
              ListItem() {
                // Title and state are the core's. The relationship is a
                // protocol token with no display label from the core yet.
                Button(`${child.title || child.id} · ${child.state}`)
                  .buttonStyle(ButtonStyleMode.TEXTUAL)
                  .onClick((): void => { this.core.openAgent(child.id ?? '', this.chat().deviceId ?? ''); })
              }
            }, (child: pb.v1.IAgentSession): string => child.id ?? '')
          }
        }.width('100%').layoutWeight(1).padding(16)
      }
    }
    .width('100%').height('100%')
    .bindSheet($$this.reviewingCode, this.codeReview(), { height: '85%', title: { title: $r('app.string.chat_review_command') }, onDisappear: (): void => { this.core.codeAction(pb.app.CodeAction.Action.DISMISS); } })
  }

  @Builder
  codeReview() {
    Scroll() {
      Column({ space: 20 }) {
        Text(this.chat().codePreview?.deviceName ?? '').fontSize(18).fontWeight(FontWeight.Medium)
        Text(this.chat().codePreview?.cwd ?? '').fontSize(12).fontFamily('monospace').copyOption(CopyOptions.LocalDevice)
        Text(this.chat().codePreview?.code ?? '').fontSize(14).fontFamily('monospace').copyOption(CopyOptions.LocalDevice)
        Text($r('app.string.chat_review_hint')).fontSize(14).opacity(0.7)
        Button($r('app.string.chat_run_and_return')).width('100%').onClick((): void => {
          this.core.codeAction(pb.app.CodeAction.Action.RUN, this.chat().codePreview?.id ?? '');
          this.contentTab = 'Terminal';
        })
        Button($r('app.string.common_cancel')).buttonStyle(ButtonStyleMode.TEXTUAL)
          .onClick((): void => { this.core.codeAction(pb.app.CodeAction.Action.DISMISS); })
      }.width('100%').alignItems(HorizontalAlign.Start).padding(20)
    }.width('100%')
  }

  @Builder
  runHistory() {
    if (this.chat().codeError) { Text(this.chat().codeError ?? '').fontSize(12).fontColor(Color.Red).padding(8) }
    if ((this.chat().codeRuns ?? []).length > 0) {
      Scroll() {
        Row({ space: 12 }) {
          ForEach(this.chat().codeRuns ?? [], (run: pb.app.ICodeRunView): void => {
            CodeRunCard({ item: run, core: this.core })
          }, (run: pb.app.ICodeRunView): string => run.run?.id ?? '')
        }
      }.scrollable(ScrollDirection.Horizontal).width('100%').padding(12)
    }
  }

  @Builder
  blockView(block: pb.app.IChatBlock) {
    if (blockPresentation(block.kind ?? '') === BlockPresentation.Working) {
      WorkingGroup({ block: block, core: this.core })
    } else if (blockPresentation(block.kind ?? '') === BlockPresentation.Activity) {
      ActivityGroup({ block: block })
    } else if (blockPresentation(block.kind ?? '') === BlockPresentation.Reasoning) {
      ReasoningRow({ block: block, core: this.core })
    } else if (blockPresentation(block.kind ?? '') === BlockPresentation.Diff && (block.diffs ?? []).length > 0) {
      Column({ space: 8 }) {
        ForEach(block.diffs ?? [], (file: pb.app.IChatDiffFile): void => {
          DiffFileCard({ file: file })
        }, (file: pb.app.IChatDiffFile): string => file.id ?? '')
      }
      .width('100%')
    } else if (blockPresentation(block.kind ?? '') === BlockPresentation.Notice) {
      Text(block.title ?? '').fontSize(12).opacity(0.6).width('100%').padding({ top: 4, bottom: 4 })
    } else if (blockPresentation(block.kind ?? '') === BlockPresentation.CompactContext) {
      CompactContext({ message: block.message ?? pb.v1.AgentMessage.create(), core: this.core })
    } else if (blockPresentation(block.kind ?? '') === BlockPresentation.ProviderCard) {
      Column({ space: 8 }) {
        Text(block.title ?? '').fontSize(12).opacity(0.6)
        MessageBubble({ message: block.message ?? pb.v1.AgentMessage.create(), parts: block.parts ?? [], core: this.core })
      }
      .alignItems(HorizontalAlign.Start).width('100%').padding(12).borderRadius(12).backgroundColor('#0F808080')
    } else if (blockPresentation(block.kind ?? '') === BlockPresentation.AdmittedSend) {
      // Rust words where the send stands; the row only shows it.
      Column({ space: 4 }) {
        Column() {
          MessageBubble({ message: block.message ?? pb.v1.AgentMessage.create(), core: this.core })
        }
        .width('100%').opacity(0.85)
        Text(block.title ?? '').fontSize(12).opacity(0.6).padding({ right: 4 })
      }
      .alignItems(HorizontalAlign.End).width('100%')
    } else if (blockPresentation(block.kind ?? '') === BlockPresentation.Summary) {
      Column() {
        TurnChanges({ message: block.message ?? pb.v1.AgentMessage.create(),
          open: (path: string): void => { this.core.openChange(block.message?.id ?? '', path); } })
        if (!block.changesOnly) {
          TurnFooter({ message: block.message ?? pb.v1.AgentMessage.create() })
        }
      }
    } else {
      MessageBubble({ message: block.message ?? pb.v1.AgentMessage.create(), parts: block.parts ?? [], core: this.core })
    }
  }

  @Builder
  interactionCard(interaction: pb.v1.IPendingInteraction) {
    InteractionCard({
      interaction: interaction,
      submitting: (this.chat().respondingInteraction ?? '') !== '',
      error: this.chat().responseError ?? '',
      outcomeUnknown: this.chat().responseUnknown === true,
      respond: (option: string, answers: pb.v1.IQuestionAnswer[]): void => {
        this.core.agentRespond(interaction.id ?? '', option, '', answers);
      },
    })
  }
}

class PickedAttachment {
  id: string = util.generateRandomUUID();
  uri: string = '';
  value: pb.v1.IAgentAttachment = pb.v1.AgentAttachment.create();
  image: boolean = false;
}

const mediaTypes: Map<string, string> = new Map<string, string>([
  ['jpg', 'image/jpeg'], ['jpeg', 'image/jpeg'], ['png', 'image/png'], ['gif', 'image/gif'], ['webp', 'image/webp'],
  ['heic', 'image/heic'], ['heif', 'image/heif'], ['bmp', 'image/bmp'], ['pdf', 'application/pdf'],
  ['txt', 'text/plain'], ['md', 'text/markdown'], ['json', 'application/json'], ['csv', 'text/csv'],
  ['log', 'text/plain'], ['yaml', 'application/yaml'], ['yml', 'application/yaml'], ['zip', 'application/zip'],
]);

function fileName(uri: string): string {
  const last = uri.split('/').pop() ?? 'file';
  try { return decodeURIComponent(last); } catch (e) { return last; }
}

function mediaType(name: string): string {
  const dot = name.lastIndexOf('.');
  return dot < 0 ? 'application/octet-stream' : (mediaTypes.get(name.substring(dot + 1).toLowerCase()) ?? 'application/octet-stream');
}

/**
 * The draft and its attachments. Sending hands both to the core with a
 * draft id; the draft is cleared only when the core reports that id as sent,
 * so a failed send keeps what the user wrote.
 */
@ComponentV2
export struct ChatComposer {
  @Param @Require core: MusterCore;
  @Param @Require chat: pb.app.IChatView;
  /** Top-and-bottom layout: focus the field and use the compact keyboard. */
  @Param stacked: boolean = false;
  /** The device's voice settings, for the sheet the mic opens before voice input is set up (ADR 0020). */
  @Param voiceInput: pb.v1.IVoiceInputStatus = NO_VOICE_STATUS;
  @Local voiceSetup: boolean = false;
  @Local chatOptions: boolean = false;
  @Local text: string = '';
  /** Changes with every keystroke; the core clears a draft by its exact revision. */
  @Local draftRevision: string = '';
  @Local attachments: PickedAttachment[] = [];
  @Local importing: boolean = false;
  @Local error: string = '';
  @Local preview: string = '';
  @Local previewing: boolean = false;
  private submittedDraft: string = '';
  private submittedRevision: string = '';
  private registration: string = '';

  // The draft the core issued for this conversation, and the snapshot it
  // reads with every intent sent while this composer is on screen. The key
  // is the core's, never a path the shell made up.
  aboutToAppear(): void {
    this.text = this.chat.draft?.text ?? '';
    this.draftRevision = this.chat.draft?.revision || util.generateRandomUUID();
    const key = this.chat.draft?.key ?? '';
    this.registration = this.core.composerDraft.register((): pb.app.IChatDraft =>
      ({ key: key, text: this.text, revision: this.draftRevision }));
  }

  aboutToDisappear(): void {
    this.core.composerDraft.unregister(this.registration);
    this.registration = '';
  }

  @Monitor('chat')
  chatChanged(): void {
    // Older snapshots cannot overwrite newer keystrokes: only this exact
    // revision, which the core clears when a send finishes after re-entry.
    const draft = this.chat.draft;
    if (draft && (draft.revision ?? '') === this.draftRevision && (draft.text ?? '') !== this.text) {
      this.text = draft.text ?? '';
    }
    // Set up and switched on: the voice settings have done their job.
    if (this.voiceSetup && this.chat.voice?.available === true) this.voiceSetup = false;
    const sent = this.chat.sentDraftId ?? '';
    if (sent !== '' && sent === this.submittedDraft) {
      if (this.draftRevision === this.submittedRevision) {
        this.text = '';
        this.attachments = [];
        this.error = '';
      }
      this.submittedDraft = '';
    }
  }

  private typed(value: string): void {
    this.text = value;
    this.draftRevision = util.generateRandomUUID();
  }

  private busy(): boolean { return this.chat.sending === true || this.importing; }

  /** The suggestion shows as ghost text in the empty composer (ADR 0010). */
  private suggesting(): boolean { return this.text === '' && (this.chat.composerSuggestion ?? '') !== ''; }

  /** Copies the suggestion into the draft; false when there was none to take. */
  private acceptSuggestion(): boolean {
    if (!this.suggesting() || this.busy()) return false;
    this.typed(this.chat.composerSuggestion ?? '');
    return true;
  }
  private empty(): boolean { return this.text.trim() === '' && this.attachments.length === 0; }
  /** Rust sets the limit to zero where attachments are not offered (desktop chats). */
  private acceptsAttachments(): boolean { return (this.chat.attachmentCountLimit ?? 0) > 0; }

  /** `releasing`: the unconfirmed send's token, once the user has checked the Mac. */
  private send(releasing: string = ''): void {
    if (this.empty() || this.busy()) return;
    this.submittedDraft = util.generateRandomUUID();
    this.submittedRevision = this.draftRevision;
    this.core.agentSend(this.text, this.attachments.map((a: PickedAttachment): pb.v1.IAgentAttachment => a.value),
      this.submittedDraft, releasing);
  }

  /** Reads a picked file within the core's advertised limits. */
  private add(uri: string, image: boolean): void {
    const countLimit = this.chat.attachmentCountLimit ?? 0;
    const bytesLimit = uint64(this.chat.attachmentBytesLimit);
    const used = this.attachments.reduce((sum: number, a: PickedAttachment): number => sum + (a.value.data?.length ?? 0), 0);
    const file = fileIo.openSync(uri, fileIo.OpenMode.READ_ONLY);
    try {
      const size = fileIo.statSync(file.fd).size;
      if (this.attachments.length >= countLimit || used + size > bytesLimit) {
        throw new Error(str($r('app.string.chat_attachment_limit'), countLimit, bytesText(bytesLimit)));
      }
      const buffer = new ArrayBuffer(size);
      const read = fileIo.readSync(file.fd, buffer);
      const picked = new PickedAttachment();
      const name = fileName(uri);
      picked.uri = uri;
      picked.image = image || mediaType(name).startsWith('image/');
      picked.value = pb.v1.AgentAttachment.create({ name: name, mediaType: mediaType(name), data: new Uint8Array(buffer, 0, read) });
      this.attachments = this.attachments.concat([picked]);
      this.error = '';
    } finally {
      fileIo.closeSync(file);
    }
  }

  private async pickPhotos(): Promise<void> {
    const options = new photoAccessHelper.PhotoSelectOptions();
    options.MIMEType = photoAccessHelper.PhotoViewMIMETypes.IMAGE_TYPE;
    options.maxSelectNumber = Math.max(1, (this.chat.attachmentCountLimit ?? 1) - this.attachments.length);
    const result = await new photoAccessHelper.PhotoViewPicker().select(options);
    this.addAll(result.photoUris, true);
  }

  private async pickFiles(): Promise<void> {
    const options = new picker.DocumentSelectOptions();
    options.maxSelectNumber = Math.max(1, (this.chat.attachmentCountLimit ?? 1) - this.attachments.length);
    const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
    const uris = await new picker.DocumentViewPicker(context).select(options);
    this.addAll(uris, false);
  }

  private addAll(uris: string[], images: boolean): void {
    this.importing = true;
    try {
      for (const uri of uris) {
        try { this.add(uri, images); } catch (e) { this.error = (e as Error).message; }
      }
    } finally {
      this.importing = false;
    }
  }

  private attachMenu(): MenuElement[] {
    return [
      { value: $r('app.string.chat_photo_library'), action: (): void => {
        this.pickPhotos().catch((e: Error): void => { this.error = e.message; });
      } },
      { value: $r('app.string.chat_add_files'), action: (): void => {
        this.pickFiles().catch((e: Error): void => { this.error = e.message; });
      } },
    ];
  }

  build() {
    Column({ space: 6 }) {
      if (this.chat.unconfirmed) {
        this.unconfirmedCard(this.chat.unconfirmed ?? pb.app.UnconfirmedSend.create())
      }
      Column({ space: 8 }) {
        if (this.attachments.length > 0) {
          Scroll() {
            Row({ space: 8 }) {
              ForEach(this.attachments, (item: PickedAttachment): void => { this.attachment(item) },
                (item: PickedAttachment): string => item.id)
            }
            .padding(2)
          }
          .scrollable(ScrollDirection.Horizontal).scrollBar(BarState.Off).width('100%').align(Alignment.Start)
        }
        // The provider's suggested next prompt is the empty field's ghost
        // text (the core's placeholder); Tab or Use takes it (ADR 0010).
        Row({ space: 4 }) {
          MusterTextArea({ text: this.text, placeholder: this.chat.composerPlaceholder || $r('app.string.chat_follow_up'),
            transparent: true, editable: !this.busy(),
            autoFocus: this.stacked, compactKeyboard: this.stacked,
            onChange: (v: string): void => { this.typed(v); },
            onTab: (): boolean => this.acceptSuggestion() })
            .layoutWeight(1).padding({ left: 4, right: 4, top: 6, bottom: 6 })
          if (this.suggesting()) {
            Button($r('app.string.chat_use_suggestion_button'), { type: ButtonType.Capsule })
              .height(32).fontSize(13).enabled(!this.busy())
              .backgroundColor(Color.Transparent).fontColor($r('sys.color.font_secondary'))
              .accessibilityText($r('app.string.chat_use_suggestion'))
              .onClick((): void => { this.acceptSuggestion(); })
          }
        }
        .width('100%').alignItems(VerticalAlign.Top)
        Row({ space: 8 }) {
          if (this.acceptsAttachments()) {
            Button({ type: ButtonType.Circle }) {
              SymbolGlyph($r('sys.symbol.plus')).fontSize(20).fontColor([$r('sys.color.font_primary')])
            }
            .width(44).height(44).backgroundColor(Color.Transparent).enabled(!this.busy())
            .accessibilityText($r('app.string.chat_add_attachment'))
            .bindMenu(this.attachMenu())
          }
          if (this.chat.canChooseModel === true) {
            Button($r('app.string.chat_options_model'), { type: ButtonType.Capsule })
              .height(36).fontSize(14).buttonStyle(ButtonStyleMode.TEXTUAL).enabled(!this.busy())
              .accessibilityText($r('app.string.chat_model_and_effort'))
              .onClick((): void => { this.chatOptions = true; })
              .bindSheet($$this.chatOptions, this.chatOptionsSheet(),
                { height: '70%', title: { title: $r('app.string.chat_model_and_effort') } })
          }
          Blank().layoutWeight(1)
          if (this.busy()) { LoadingProgress().width(20).height(20) }
          // Not set up yet: the mic opens the voice settings instead of recording.
          if (this.chat.voice?.setup === true) {
            // A label rather than a microphone glyph this shell has not built with yet.
            Button({ type: ButtonType.Capsule }) {
              Text($r('app.string.voice_button')).fontSize(13).fontColor($r('sys.color.font_secondary'))
            }
            .height(32).padding({ left: 10, right: 10 }).backgroundColor($r('sys.color.comp_background_tertiary'))
            .accessibilityText($r('app.string.voice_set_up'))
            .onClick((): void => { this.voiceSetup = true; })
          }
          if (this.chat.canInterrupt === true && this.empty() && this.chat.sending !== true) {
            Button({ type: ButtonType.Circle }) {
              SymbolGlyph($r('sys.symbol.stop_circle_fill')).fontSize(30).fontColor([$r('app.color.action')])
            }
            .width(44).height(44).backgroundColor(Color.Transparent).accessibilityText($r('app.string.common_stop'))
            .onClick((): void => { this.core.agentInterrupt(); })
          } else {
            Button({ type: ButtonType.Circle }) {
              SymbolGlyph($r('sys.symbol.arrow_up_circle_fill')).fontSize(32).fontColor([$r('sys.color.font_primary')])
            }
            .width(44).height(44).backgroundColor(Color.Transparent).accessibilityText($r('app.string.chat_send_message'))
            .enabled(!this.empty() && !this.busy()).opacity(!this.empty() && !this.busy() ? 1 : 0.35)
            .onClick((): void => { this.send(); })
          }
        }
        .width('100%').alignItems(VerticalAlign.Bottom)
      }
      .width('100%').padding(8).borderRadius(24)
      .backgroundColor($r('app.color.composer')).border({ width: 1, color: $r('app.color.border') })
      .bindSheet($$this.voiceSetup, this.voiceSheet(), { height: '80%', title: { title: $r('app.string.voice_input_title') } })
      if (this.error !== '') {
        Text(this.error).fontSize(12).fontColor('#C62828').copyOption(CopyOptions.LocalDevice).padding({ left: 8 })
      }
    }
    .width('100%')
    .bindSheet($$this.previewing, this.previewSheet(), { height: '80%' })
  }

  @Builder
  chatOptionsSheet() {
    ChatOptionsSheet({ core: this.core, chat: this.chat })
  }

  @Builder
  attachment(item: PickedAttachment) {
    Row({ space: 8 }) {
      if (item.image) {
        Image(item.uri).width(56).height(56).objectFit(ImageFit.Cover).borderRadius(8)
          .onClick((): void => { this.preview = item.uri; this.previewing = true; })
      } else {
        SymbolGlyph($r('sys.symbol.doc')).fontSize(28).fontColor([$r('sys.color.font_secondary')]).width(40)
      }
      Column({ space: 2 }) {
        Text(item.value.name ?? '').fontSize(12).maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis })
          .constraintSize({ maxWidth: 140 })
        Text(bytesText(item.value.data?.length ?? 0)).fontSize(11).opacity(0.6)
      }
      .alignItems(HorizontalAlign.Start)
      Button({ type: ButtonType.Circle }) {
        SymbolGlyph($r('sys.symbol.xmark')).fontSize(14).fontColor([$r('sys.color.font_secondary')])
      }
      .width(28).height(28).backgroundColor(Color.Transparent).enabled(!this.busy())
      .accessibilityText($r('app.string.chat_remove_attachment', item.value.name ?? ''))
      .onClick((): void => { this.attachments = this.attachments.filter((a: PickedAttachment): boolean => a.id !== item.id); })
    }
    .padding(6).borderRadius(12).backgroundColor($r('sys.color.comp_background_primary'))
  }

  @Builder
  voiceSheet() {
    VoiceSetupSheet({ core: this.core, status: this.voiceInput })
  }

  @Builder
  previewSheet() {
    Image(this.preview).objectFit(ImageFit.Contain).width('100%').height('100%').padding(16)
  }

  /**
   * The Mac refused the last send: an earlier one has no receipt from the
   * desktop app. Once the user has looked at the conversation on the Mac
   * and it is not there, this draft goes again and releases it.
   */
  @Builder
  unconfirmedCard(refusal: pb.app.IUnconfirmedSend) {
    Column({ space: 6 }) {
      Text($r('app.string.chat_unconfirmed_title')).fontSize(14).fontWeight(FontWeight.Medium)
      Text($r('app.string.chat_unconfirmed_body')).fontSize(12)
      Text(refusal.message ?? '').fontSize(11).opacity(0.7).copyOption(CopyOptions.LocalDevice)
      Button($r('app.string.chat_unconfirmed_send')).fontSize(13).height(32).backgroundColor('#FB8C00').fontColor(Color.White)
        .enabled(!this.empty() && !this.busy())
        .onClick((): void => { this.send(refusal.token ?? ''); })
    }
    .alignItems(HorizontalAlign.Start).width('100%').padding(12).borderRadius(14).backgroundColor('#1FFB8C00')
  }
}

/** Draft selections are user input only; Shared Rust validates and submits them. */
@ComponentV2
export struct InteractionCard {
  @Param @Require interaction: pb.v1.IPendingInteraction;
  @Param submitting: boolean = false;
  @Param error: string = '';
  @Param outcomeUnknown: boolean = false;
  @Param @Require respond: (option: string, answers: pb.v1.IQuestionAnswer[]) => void;
  @Local expanded: boolean = false;
  @Local selections: Map<string, string[]> = new Map<string, string[]>();
  @Local custom: string[] = [];
  @Local answers: Map<string, string> = new Map<string, string>();
  private shown: string = '';

  aboutToAppear(): void { this.shown = this.interaction.id ?? ''; }

  @Monitor('interaction')
  reset(): void {
    if ((this.interaction.id ?? '') === this.shown) return;
    this.shown = this.interaction.id ?? '';
    this.selections = new Map<string, string[]>();
    this.custom = [];
    this.answers = new Map<string, string>();
  }

  private selected(question: string, option: string): boolean {
    return (this.selections.get(question) ?? []).indexOf(option) >= 0;
  }

  private toggle(question: pb.v1.IInteractionQuestion, option: string): void {
    const id = question.id ?? '';
    const current = this.selections.get(id) ?? [];
    const next = new Map<string, string[]>(this.selections);
    if (question.multiSelect) {
      next.set(id, current.indexOf(option) >= 0 ? current.filter((o: string): boolean => o !== option) : current.concat([option]));
    } else {
      next.set(id, [option]);
      this.custom = this.custom.filter((q: string): boolean => q !== id);
    }
    this.selections = next;
  }

  private toggleOther(question: pb.v1.IInteractionQuestion): void {
    const id = question.id ?? '';
    if (this.custom.indexOf(id) >= 0) {
      this.custom = this.custom.filter((q: string): boolean => q !== id);
    } else {
      this.custom = this.custom.concat([id]);
      if (!question.multiSelect) {
        const next = new Map<string, string[]>(this.selections);
        next.set(id, []);
        this.selections = next;
      }
    }
  }

  private writes(question: pb.v1.IInteractionQuestion): boolean {
    return this.custom.indexOf(question.id ?? '') >= 0 || (question.options ?? []).length === 0;
  }

  private submit(): void {
    const answers: pb.v1.IQuestionAnswer[] = (this.interaction.questions ?? []).map(
      (question: pb.v1.IInteractionQuestion): pb.v1.IQuestionAnswer => {
        const id = question.id ?? '';
        return {
          questionId: id,
          optionIds: (question.options ?? []).filter((o: pb.v1.IQuestionOption): boolean => this.selected(id, o.id ?? ''))
            .map((o: pb.v1.IQuestionOption): string => o.id ?? ''),
          text: this.writes(question) ? (this.answers.get(id) ?? '') : '',
        };
      });
    this.respond('', answers);
  }

  build() {
    if (this.interaction.optional) {
      Column({ space: 10 }) {
        Row({ space: 6 }) {
          Text($r('app.string.chat_optional_answer')).fontSize(14).opacity(0.7)
          SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(12).rotate({ angle: this.expanded ? -90 : 180 })
            .fontColor([$r('sys.color.font_secondary')])
        }
        .onClick((): void => { this.expanded = !this.expanded; })
        if (this.expanded) { this.card() }
      }
      .alignItems(HorizontalAlign.Start).width('100%')
    } else {
      this.card()
    }
  }

  @Builder
  card() {
    Column({ space: 14 }) {
      Text(this.interaction.optional ? $r('app.string.chat_optional_answer') :
        (this.interaction.kind === 'question' ? $r('app.string.chat_input_needed') : $r('app.string.chat_approval_needed')))
        .fontSize(16).fontWeight(FontWeight.Medium)
      if ((this.interaction.questions ?? []).length === 0) {
        Text(this.interaction.prompt ?? '').copyOption(CopyOptions.LocalDevice)
        Column({ space: 8 }) {
          // The core's actions: the label in this app's language, the id sent back.
          ForEach(this.interaction.actions ?? [], (action: pb.v1.IInteractionAction): void => {
            Button(action.label ?? '').buttonStyle(ButtonStyleMode.NORMAL)
              .fontColor(action.role === pb.v1.InteractionAction.Role.DESTRUCTIVE ? Color.Red : undefined)
              .onClick((): void => { this.respond(action.id ?? '', []); })
          }, (action: pb.v1.IInteractionAction): string => action.id ?? '')
        }
        .alignItems(HorizontalAlign.Start)
      } else {
        ForEach(this.interaction.questions ?? [], (question: pb.v1.IInteractionQuestion, index: number): void => {
          this.questionView(question, index)
        }, (question: pb.v1.IInteractionQuestion): string => question.id ?? '')
        Button() {
          Row({ space: 8 }) {
            if (this.submitting) { LoadingProgress().width(18).height(18).color(Color.White) }
            Text(this.submitting ? $r('app.string.chat_submitting') : $r('app.string.chat_submit_answers')).fontColor(Color.White)
          }
        }
        .width('100%').height(44).onClick((): void => { this.submit(); })
      }
      if (this.error !== '') {
        Text(this.error).fontSize(13).fontColor('#C62828')
      }
      if (this.outcomeUnknown) {
        Text($r('app.string.chat_check_answer')).fontSize(12).opacity(0.7)
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%').padding(16).borderRadius(18)
    .backgroundColor($r('sys.color.comp_background_tertiary'))
    .enabled(!this.submitting && !this.outcomeUnknown)
  }

  @Builder
  questionView(question: pb.v1.IInteractionQuestion, index: number) {
    Column({ space: 8 }) {
      if (index > 0) { Divider() }
      Row({ space: 6 }) {
        Text(`${index + 1} / ${(this.interaction.questions ?? []).length}`).fontSize(12).opacity(0.7) // i18n: numbers
        if ((question.header ?? '') !== '') { Text(question.header ?? '').fontSize(12).opacity(0.7) }
        Blank()
        Text(question.multiSelect ? $r('app.string.chat_select_all_that_apply') : $r('app.string.chat_select_one'))
          .fontSize(12).opacity(0.7)
      }
      .width('100%')
      Text(question.prompt ?? '').fontSize(15).fontWeight(FontWeight.Medium).copyOption(CopyOptions.LocalDevice)
      ForEach(question.options ?? [], (option: pb.v1.IQuestionOption): void => {
        this.choice(question.multiSelect === true, this.selected(question.id ?? '', option.id ?? ''),
          option.label ?? '', option.description ?? '', (): void => { this.toggle(question, option.id ?? ''); })
      }, (option: pb.v1.IQuestionOption): string => option.id ?? '')
      if (question.allowText) {
        if ((question.options ?? []).length > 0) {
          this.choice(question.multiSelect === true, this.custom.indexOf(question.id ?? '') >= 0,
            str($r('app.string.chat_other')), str($r('app.string.chat_other_detail')), (): void => { this.toggleOther(question); })
        }
        if (this.writes(question)) {
          MusterTextArea({ text: this.answers.get(question.id ?? '') ?? '', placeholder: $r('app.string.chat_your_answer'),
            minHeight: 60,
            onChange: (v: string): void => {
              const next = new Map<string, string>(this.answers);
              next.set(question.id ?? '', v);
              this.answers = next;
            } })
            .accessibilityText(question.prompt ?? '')
        }
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%')
  }

  @Builder
  choice(multi: boolean, selected: boolean, label: string, detail: string, toggle: () => void) {
    Row({ space: 10 }) {
      if (multi) {
        Checkbox().select(selected).hitTestBehavior(HitTestMode.None)
      } else {
        Radio({ value: label, group: `${this.interaction.id}-${label}` }).checked(selected).hitTestBehavior(HitTestMode.None)
      }
      Column({ space: 4 }) {
        Text(label).fontSize(15).fontWeight(selected ? FontWeight.Medium : FontWeight.Normal)
        if (detail !== '') { Text(detail).fontSize(13).opacity(0.7) }
      }
      .alignItems(HorizontalAlign.Start).layoutWeight(1)
    }
    .width('100%').padding(12).borderRadius(10)
    .border({ width: 1, color: selected ? $r('app.color.accent') : $r('sys.color.comp_divider') })
    .backgroundColor(selected ? $r('app.color.accent_faint') : $r('sys.color.comp_background_primary'))
    .accessibilitySelected(selected)
    .onClick((): void => { toggle(); })
  }
}

/** A turn's working phase: commentary and tool groups, folded once the turn completes. */
@ComponentV2
export struct WorkingGroup {
  @Param @Require block: pb.app.IChatBlock;
  @Param core: MusterCore | null = null;
  /** The reader's choice; until then the core's default_expanded applies. */
  @Local toggled: boolean | null = null;
  /** Now, in whole seconds, for a running turn's clock (ADR 0010). */
  @Local now: number = Math.floor(Date.now() / 1000);
  private clock: number = -1;

  aboutToAppear(): void {
    // Only a running turn's block ticks; a finished one never gains a clock.
    if (!this.block.completed) {
      this.clock = setInterval((): void => {
        if (uint64(this.block.progress?.startedUnix) > 0) { this.now = Math.floor(Date.now() / 1000); }
      }, 1000);
    }
  }
  aboutToDisappear(): void { if (this.clock >= 0) { clearInterval(this.clock); } }
  /** Rust's start time and token label beside the title; the clock ticks here. */
  private title(): string {
    const progress = this.block.progress;
    return progress ? workingTitle(this.block.title ?? '', uint64(progress.startedUnix), progress.tokensLabel ?? '', this.now)
      : (this.block.title ?? '');
  }

  private expanded(): boolean { return this.toggled ?? (this.block.defaultExpanded === true); }
  /** Steps exist to show: loaded children, or a collapsed turn's work (ADR 0010). */
  private foldable(): boolean { return (this.block.children?.length ?? 0) > 0 || !!this.block.details; }
  /** Rust decides the state; an expanded group asks for steps it does not have. */
  private stepSymbol(status: string): string {
    if (status === 'failed' || status === 'interrupted') return '⚠';
    if (status === 'completed') return '✓';
    return status === 'running' ? '◌' : '○';
  }
  private load(): void { this.core?.agentLoadWork(this.block.id ?? ''); }

  build() {
    Column({ space: 12 }) {
      Row({ space: 8 }) {
        if (!this.block.completed) {
          LoadingProgress().width(16).height(16)
        } else if (this.foldable()) {
          // A finished turn; a complete bare marker waits on someone (ADR 0010).
          SymbolGlyph($r('sys.symbol.checkmark')).fontSize(14).fontColor([$r('sys.color.font_secondary')])
        }
        // Tabular digits keep the clock's width steady as it ticks.
        Text(this.title()).fontSize(14).opacity(0.7).fontFeature('"tnum" on').maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis }).layoutWeight(1)
        if (this.foldable()) {
          SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(12).rotate({ angle: this.expanded() ? -90 : 180 })
            .fontColor([$r('sys.color.font_secondary')])
        }
      }
      .width('100%').padding({ top: 4, bottom: 4 })
      .accessibilityText(plain(this.foldable() ? (this.expanded() ? $r('app.string.common_expanded_a11y', this.title()) :
        $r('app.string.common_collapsed_a11y', this.title())) : this.title()))
      .onClick((): void => {
        if (this.foldable()) { this.toggled = !this.expanded(); }
      })
      if (this.expanded()) {
        ForEach(this.block.children ?? [], (child: pb.app.IChatBlock): void => {
          if (workingChildPresentation(child.kind ?? '') === BlockPresentation.Activity) {
            ActivityGroup({ block: child })
          } else if (workingChildPresentation(child.kind ?? '') === BlockPresentation.Reasoning) {
            ReasoningRow({ block: child, core: this.core })
          } else if (workingChildPresentation(child.kind ?? '') === BlockPresentation.Notice) {
            Text(child.title ?? '').fontSize(12).opacity(0.6)
          } else {
            MessageBubble({ message: child.message ?? pb.v1.AgentMessage.create(), parts: child.parts ?? [], core: this.core })
          }
        }, (child: pb.app.IChatBlock): string => child.id ?? '')
        if (this.block.details === 'unloaded' || this.block.details === 'loading') {
          Row({ space: 8 }) {
            LoadingProgress().width(14).height(14)
            Text($r('app.string.chat_loading_steps')).fontSize(12).opacity(0.6)
          }
          .onAppear((): void => { if (this.block.details === 'unloaded') { this.load(); } })
        } else if (this.block.details === 'failed') {
          Row({ space: 8 }) {
            Text(this.block.detailsError ?? '').fontSize(12).opacity(0.6).maxLines(3).layoutWeight(1)
            Button($r('app.string.common_retry')).fontSize(12).onClick((): void => { this.load(); })
          }
          .width('100%')
        }
      } else {
        ForEach(this.block.stepPreview ?? [], (step: pb.app.IChatActivityRow): void => {
          Text(`${this.stepSymbol(step.status ?? '')}  ${step.title ?? ''}`).fontSize(14).width('100%')
            .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
            .onClick((): void => { this.toggled = true; })
        }, (step: pb.app.IChatActivityRow): string => JSON.stringify([step.id, step.title, step.status]))
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%')
  }
}

@ComponentV2
export struct ActivityGroup {
  @Param @Require block: pb.app.IChatBlock;
  @Local toggled: boolean | undefined = undefined;
  private expanded(): boolean { return this.toggled ?? (this.block.defaultExpanded === true); }

  build() {
    Column({ space: 8 }) {
      Row({ space: 8 }) {
        Text('⌘').fontSize(14).opacity(0.6).width(20) // i18n: symbol
        Text(this.block.title || $r('app.string.chat_tool_activity')).fontSize(14).opacity(0.7).maxLines(1).layoutWeight(1)
        SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(12).rotate({ angle: this.expanded() ? -90 : 180 })
          .fontColor([$r('sys.color.font_secondary')])
      }
      .width('100%').padding({ top: 4, bottom: 4 })
      .accessibilityText(this.expanded() ?
        $r('app.string.common_expanded_a11y', this.block.title || str($r('app.string.chat_tool_activity'))) :
        $r('app.string.common_collapsed_a11y', this.block.title || str($r('app.string.chat_tool_activity'))))
      .onClick((): void => { this.toggled = !this.expanded(); })
      // Shared Rust gives every activity group its rows (calls paired with output).
      if (this.expanded()) {
        ForEach(this.block.activityRows ?? [], (row: pb.app.IChatActivityRow): void => {
          ToolActivityRow({ row: row })
        }, (row: pb.app.IChatActivityRow): string => row.id ?? '')
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%')
  }
}

@ComponentV2
export struct ToolActivityRow {
  @Param @Require row: pb.app.IChatActivityRow;
  @Local expanded: boolean = false;

  private symbol(): string {
    if (this.row.category === 'read') return '📖'; // i18n: symbol
    if (this.row.category === 'search') return '🔍'; // i18n: symbol
    return '›_'; // i18n: symbol
  }

  build() {
    Column({ space: 8 }) {
      Row({ space: 8 }) {
        Text(this.symbol()).fontSize(12).opacity(0.6).width(20)
        Text(this.row.title ?? '').fontSize(14).opacity(0.7).maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis })
          .layoutWeight(1)
        SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(12).rotate({ angle: this.expanded ? -90 : 180 })
          .fontColor([$r('sys.color.font_secondary')])
      }
      .width('100%').padding({ top: 3, bottom: 3 })
      .onClick((): void => { this.expanded = !this.expanded; })
      if (this.expanded) {
        Column({ space: 10 }) {
          Text(this.row.category === 'shell' ? 'Shell' : (this.row.toolName ?? '')).fontSize(13).opacity(0.7) // i18n: tool name
          Scroll() {
            Text(this.row.detail ?? '').fontSize(12).fontFamily('monospace').copyOption(CopyOptions.LocalDevice).width('100%')
          }
          .constraintSize({ maxHeight: 280 }).align(Alignment.TopStart)
          if ((this.row.output ?? '') !== '') {
            Text($r('app.string.chat_output')).fontSize(13).opacity(0.7)
            Scroll() {
              Text(this.row.output ?? '').fontSize(12).fontFamily('monospace').copyOption(CopyOptions.LocalDevice).width('100%')
            }
            .constraintSize({ maxHeight: 280 }).align(Alignment.TopStart)
          }
          Text(this.row.isResult ? $r('app.string.chat_output_received') : $r('app.string.chat_arguments')).fontSize(11).opacity(0.6).width('100%').textAlign(TextAlign.End)
        }
        .alignItems(HorizontalAlign.Start).width('100%').padding(14).borderRadius(14)
        .backgroundColor($r('sys.color.comp_background_tertiary'))
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%')
  }
}

@ComponentV2
export struct TurnChanges {
  @Param @Require message: pb.v1.IAgentMessage;
  @Param @Require open: (path: string) => void;
  @Local expanded: boolean = true;

  private changes(): pb.v1.ITurnFileChange[] { return this.message.usage?.changes ?? []; }

  build() {
    if (this.changes().length > 0 || this.message.usage?.changesIncomplete) {
      Column({ space: 4 }) {
        Row({ space: 8 }) {
          Text($r('app.string.chat_changed_files', this.changes().length)).fontSize(14).fontWeight(FontWeight.Medium).layoutWeight(1)
          SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(12).rotate({ angle: this.expanded ? -90 : 180 })
            .fontColor([$r('sys.color.font_secondary')])
        }
        .width('100%')
        .onClick((): void => { this.expanded = !this.expanded; })
        if (this.expanded) {
          if (this.message.usage?.changesIncomplete) {
            Text($r('app.string.chat_changes_incomplete')).fontSize(12).opacity(0.7)
          }
          ForEach(this.changes(), (change: pb.v1.ITurnFileChange): void => {
            Row({ space: 8 }) {
              Column({ space: 2 }) {
                Text(change.openPath || (change.path ?? '')).fontSize(12).fontFamily('monospace').maxLines(2)
                  .textOverflow({ overflow: TextOverflow.Ellipsis })
                if ((change.previousPath ?? '') !== '') {
                  Text($r('app.string.chat_renamed_from', change.previousPath ?? '')).fontSize(10).opacity(0.6)
                }
              }
              .alignItems(HorizontalAlign.Start).layoutWeight(1)
              if (change.countsKnown) {
                Text(`+${change.additions}`).fontSize(12).fontFamily('monospace').fontColor('#43A047') // i18n: diff count
                Text(`−${change.deletions}`).fontSize(12).fontFamily('monospace').fontColor('#C62828') // i18n: diff count
              } else {
                // The core's change kind id, shown as it comes (as the Apple shell does).
                Text(capitalized(change.kind ?? '')).fontSize(12).opacity(0.7)
              }
            }
            .width('100%').padding({ top: 10, bottom: 10 })
            .onClick((): void => { this.open(change.path ?? ''); })
          }, (change: pb.v1.ITurnFileChange): string => change.path ?? '')
        }
      }
      .alignItems(HorizontalAlign.Start).width('100%').padding(12).margin({ top: 10 }).borderRadius(12)
      .backgroundColor('#0F808080').border({ width: 1, color: '#26808080' })
    }
  }
}

@ComponentV2
export struct TurnFooter {
  @Param @Require message: pb.v1.IAgentMessage;
  @Local details: boolean = false;

  private usage(): pb.v1.ITurnUsage { return this.message.usage ?? pb.v1.TurnUsage.create(); }
  private expiry(): pb.v1.ICacheExpiry | null { return this.usage().cacheExpiry ?? null; }

  /** Input, output and cache hit for the whole turn. */
  private tokens(): string {
    const usage = this.usage();
    const counts = str($r('app.string.chat_usage_counts'), grouped(uint64(usage.inputTokens)), grouped(uint64(usage.outputTokens)));
    if (usage.tokensKnown) {
      return usage.cacheHitKnown ?
        str($r('app.string.chat_usage_turn'), counts, `${(usage.cacheHitPercent ?? 0).toFixed(1)}%`) :
        str($r('app.string.chat_usage_turn_no_hit'), counts);
    }
    if (uint64(usage.requestCount) > 0) return str($r('app.string.chat_usage_partial'), counts);
    return str($r('app.string.chat_usage_unavailable'));
  }

  /** The core's TTL estimate and, to the minute, when it lapses. */
  private cache(): string {
    const expiry = this.expiry();
    if (expiry === null) return str($r('app.string.chat_cache_ttl_unavailable'));
    if (uint64(expiry.fromUnix) <= 0) return expiry.label ?? '';
    return str($r('app.string.chat_cache_until'), expiry.label ?? '', this.ends(false));
  }

  /** The estimated expiry (or range): the time alone on the turn's day, with the date otherwise. */
  private ends(seconds: boolean): string {
    const expiry = this.expiry() ?? pb.v1.CacheExpiry.create();
    const turnDay = (text: string): string => text.substring(0, text.lastIndexOf(' '));
    const clock = (unix: number): string => {
      const full = stamp(unix);
      const time = full.substring(full.lastIndexOf(' ') + 1);
      const shown = seconds ? time : time.substring(0, time.lastIndexOf(':'));
      return turnDay(full) === turnDay(stamp(uint64(this.message.tsUnix))) ? shown : `${turnDay(full)} ${shown}`;
    };
    const from = uint64(expiry.fromUnix);
    const until = uint64(expiry.untilUnix);
    return until > from ? `${clock(from)}–${clock(until)}` : clock(from); // i18n: a range of times
  }

  private detailLines(): string[] {
    const usage = this.usage();
    const requests = uint64(usage.requestCount);
    const lines: string[] = [usage.tokensKnown ?
      str($r('app.string.chat_usage_requests_tokens'), requests, grouped(uint64(usage.cacheReadTokens)),
        grouped(uint64(usage.cacheWriteTokens))) :
      str($r('app.string.chat_usage_requests_no_breakdown'), requests)];
    if (uint64(this.expiry()?.fromUnix) > 0) lines.push(str($r('app.string.chat_estimated_expiry'), this.ends(true)));
    if (usage.firstRequestCacheHitKnown) {
      lines.push(str($r('app.string.chat_first_request_hit'), `${(usage.firstRequestCacheHitPercent ?? 0).toFixed(1)}%`));
    }
    const gap = uint64(this.expiry()?.observedGapSeconds);
    if (gap > 0) lines.push(str($r('app.string.chat_observed_gap'), grouped(gap)));
    if (this.expiry() === null) {
      lines.push(str($r('app.string.chat_no_expiry')));
    } else if ((this.expiry()?.detail ?? '') !== '') {
      lines.push(this.expiry()?.detail ?? '');
    }
    lines.push(str($r('app.string.chat_hit_rate_note')));
    return lines;
  }

  private cost(): string {
    const usage = this.usage();
    if (!usage.costKnown) return str($r('app.string.chat_cost_unavailable'));
    const amount = (usage.costUsd ?? 0).toFixed(5);
    return usage.costSource === 'recorded' ? str($r('app.string.chat_cost_recorded'), amount) :
      str($r('app.string.chat_cost_estimated'), amount);
  }

  build() {
    Column({ space: 4 }) {
      Divider()
      Row() {
        Text(uint64(this.message.tsUnix) > 0 ? stamp(uint64(this.message.tsUnix)) : $r('app.string.chat_end_time_unavailable'))
          .fontSize(11)
        Blank()
        Text(this.usage().model ?? '').fontSize(11).maxLines(1)
      }
      .width('100%')
      Text(this.tokens()).fontSize(11).maxLines(1).minFontSize(9).maxFontSize(11)
        .textOverflow({ overflow: TextOverflow.Ellipsis })
      // One line for the cache; tapping it shows the details.
      Text(`${this.details ? '▾' : '▸'} ${this.cache()}`).fontSize(11).maxLines(1).minFontSize(9).maxFontSize(11) // i18n: disclosure symbol
        .textOverflow({ overflow: TextOverflow.Ellipsis }).width('100%')
        .accessibilityDescription(this.details ? $r('app.string.chat_hide_cache_details') : $r('app.string.chat_show_cache_details'))
        .onClick((): void => { this.details = !this.details; })
      if (this.details) {
        ForEach(this.detailLines(), (line: string): void => { Text(line).fontSize(11).padding({ left: 12 }) },
          (line: string, index: number): string => `${index}-${line}`)
      }
      Text(this.cost()).fontSize(11)
    }
    .alignItems(HorizontalAlign.Start).width('100%').padding({ top: 8, bottom: 8 }).opacity(0.6)
  }
}

@ComponentV2
export struct CompactContext {
  @Param @Require message: pb.v1.IAgentMessage;
  @Param core: MusterCore | null = null;
  @Local expanded: boolean = false;

  build() {
    Column({ space: 8 }) {
      Row({ space: 6 }) {
        Text($r('app.string.chat_compact_context')).fontSize(14).opacity(0.7)
        SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(12).rotate({ angle: this.expanded ? -90 : 180 })
          .fontColor([$r('sys.color.font_secondary')])
      }
      .onClick((): void => { this.expanded = !this.expanded; })
      if (this.expanded) { ChatMarkdown({ text: this.message.text ?? '', core: this.core }) }
    }
    .alignItems(HorizontalAlign.Start).width('100%').padding({ top: 6, bottom: 6 })
  }
}

/** Recorded reasoning: one quiet row, folded until the reader opens it (ADR 0009). */
@ComponentV2
export struct ReasoningRow {
  @Param @Require block: pb.app.IChatBlock;
  @Param core: MusterCore | null = null;
  /** The reader's choice; until then the core's default_expanded applies. */
  @Local toggled: boolean | undefined = undefined;
  private expanded(): boolean { return this.toggled ?? (this.block.defaultExpanded === true); }

  build() {
    Column({ space: 8 }) {
      Row({ space: 8 }) {
        Text(this.block.title ?? '').fontSize(14).opacity(0.7).maxLines(1).layoutWeight(1)
        SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(12).rotate({ angle: this.expanded() ? -90 : 180 })
          .fontColor([$r('sys.color.font_secondary')])
      }
      .width('100%').padding({ top: 4, bottom: 4 })
      .accessibilityText(this.expanded() ? $r('app.string.common_expanded_a11y', this.block.title ?? '') :
        $r('app.string.common_collapsed_a11y', this.block.title ?? ''))
      .onClick((): void => { this.toggled = !this.expanded(); })
      if (this.expanded()) {
        Column() { ChatMarkdown({ text: this.block.message?.text ?? '', core: this.core }) }
          .alignItems(HorizontalAlign.Start).width('100%').padding({ left: 12 })
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%')
  }
}

/** One file of a recorded change: its counts, and on demand its lines as Rust bounded them (ADR 0009). */
@ComponentV2
export struct DiffFileCard {
  @Param @Require file: pb.app.IChatDiffFile;
  @Local expanded: boolean = false;

  private lineNumber(n: number | null | undefined): string { return (n ?? 0) === 0 ? '' : `${n}`; }
  private sign(line: pb.app.IChatDiffLine): string {
    if (line.kind === 'add') return '+';
    if (line.kind === 'delete') return '−';
    return ' ';
  }
  private tint(line: pb.app.IChatDiffLine): string {
    if (line.kind === 'add') return '#1F43A047';
    if (line.kind === 'delete') return '#1FC62828';
    return '#00000000';
  }

  build() {
    Column() {
      Row({ space: 8 }) {
        Text(this.file.path ?? '').fontSize(12).fontFamily('monospace').maxLines(2)
          .textOverflow({ overflow: TextOverflow.Ellipsis }).layoutWeight(1)
        Text(`+${this.file.added ?? 0}`).fontSize(12).fontFamily('monospace').fontColor('#43A047') // i18n: diff count
        Text(`−${this.file.removed ?? 0}`).fontSize(12).fontFamily('monospace').fontColor('#C62828') // i18n: diff count
        SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(12).rotate({ angle: this.expanded ? -90 : 180 })
          .fontColor([$r('sys.color.font_secondary')])
      }
      .width('100%').padding(10)
      .accessibilityText(this.expanded ? $r('app.string.common_expanded_a11y', this.file.path ?? '') :
        $r('app.string.common_collapsed_a11y', this.file.path ?? ''))
      .onClick((): void => { this.expanded = !this.expanded; })
      if (this.expanded) {
        Scroll() {
          Column() {
            ForEach(this.file.lines ?? [], (line: pb.app.IChatDiffLine): void => {
              Row({ space: 6 }) {
                Text(this.lineNumber(line.oldLine)).fontSize(11).fontFamily('monospace').opacity(0.6).width(36)
                  .textAlign(TextAlign.End)
                Text(this.lineNumber(line.newLine)).fontSize(11).fontFamily('monospace').opacity(0.6).width(36)
                  .textAlign(TextAlign.End)
                Text(this.sign(line)).fontSize(11).fontFamily('monospace').width(10)
                Text(line.text ?? '').fontSize(11).fontFamily('monospace').layoutWeight(1)
                  .opacity(line.kind === 'meta' ? 0.6 : 1)
              }
              .width('100%').alignItems(VerticalAlign.Top).padding({ left: 10, right: 10, top: 1, bottom: 1 })
              .backgroundColor(this.tint(line))
            }, (line: pb.app.IChatDiffLine, index: number): string => `${index}`)
          }
          .width('100%')
        }
        .constraintSize({ maxHeight: 320 }).align(Alignment.TopStart).width('100%')
        if (this.file.truncated) {
          Text($r('app.string.chat_preview_shortened')).fontSize(12).opacity(0.6).padding(10)
        }
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%').borderRadius(10)
    .backgroundColor('#0F808080').border({ width: 1, color: '#26808080' })
  }
}

@ComponentV2
export struct MessageBubble {
  @Param parts: pb.app.IMessagePart[] = [];
  @Param @Require message: pb.v1.IAgentMessage;
  @Param core: MusterCore | null = null;

  private isUser(): boolean { return this.message.role === 'user'; }

  build() {
    Row() {
      if (this.isUser()) { Blank().constraintSize({ minWidth: 64 }) }
      Column({ space: 4 }) {
        ForEach(this.message.previewJpegs ?? [], (jpeg: Uint8Array): void => {
          Image('data:image/jpeg;base64,' + new util.Base64Helper().encodeToStringSync(jpeg))
            .width('100%').constraintSize({ maxWidth: 320, maxHeight: 260 }).objectFit(ImageFit.Contain)
            .accessibilityText($r('app.string.chat_image_preview'))
        })
        if (this.parts.some((p: pb.app.IMessagePart): boolean => p.kind !== 'markdown')) {
          ForEach(this.parts, (part: pb.app.IMessagePart): void => {
            // Any kind but Markdown (code, mermaid, a later kind) shows as code.
            if (part.kind !== 'markdown') {
              Column({ space: 10 }) {
                Row() {
                  Text(part.language ? part.language.toUpperCase() : $r('app.string.chat_code_label')).fontSize(12).layoutWeight(1)
                  if (part.commandId) {
                    Button($r('app.string.chat_run')).buttonStyle(ButtonStyleMode.TEXTUAL)
                      .onClick((): void => { this.core?.codeAction(pb.app.CodeAction.Action.PREVIEW, part.commandId ?? ''); })
                  }
                }.width('100%')
                Scroll() { Text(part.text ?? '').fontSize(13).fontFamily('monospace').copyOption(CopyOptions.LocalDevice) }
                  .scrollable(ScrollDirection.Horizontal).width('100%')
              }.padding(14).borderRadius(14).backgroundColor($r('sys.color.comp_background_tertiary')).width('100%')
            } else { ChatMarkdown({ text: part.text ?? '', core: this.core }) }
          })
        } else if (this.isUser()) {
          Text(this.message.text ?? '').fontSize(16).lineHeight(23).fontColor($r('app.color.user_text'))
            .copyOption(CopyOptions.LocalDevice)
        } else {
          ChatMarkdown({ text: this.message.text ?? '', core: this.core })
        }
      }
      .alignItems(HorizontalAlign.Start)
      .padding(this.isUser() ? { left: 16, right: 16, top: 10, bottom: 10 } : 0)
      .backgroundColor(this.isUser() ? $r('app.color.user_surface') : Color.Transparent)
      .borderRadius(this.isUser() ? 20 : 0)
      .layoutWeight(this.isUser() ? 0 : 1)
    }
    .width('100%').alignItems(VerticalAlign.Top)
    .padding({ top: 6, bottom: 6 })
  }
}


@ComponentV2
struct TraceEvent {
  @Param @Require span: pb.app.ITraceSpan;
  @Local expanded: boolean = false;
  build() {
    Column({ space: 6 }) {
      // Title and status are the core's; the duration is the shell's words.
      Button(`${this.span.title} · ${this.span.status}` +
        (this.span.durationKnown ? ` · ${str($r('app.string.chat_trace_duration'), uint64(this.span.durationSeconds))}` : ''))
        .buttonStyle(ButtonStyleMode.TEXTUAL)
        .onClick((): void => { this.expanded = !this.expanded; })
      if (uint64(this.span.startedUnix) > 0) { Text(stamp(uint64(this.span.startedUnix))).fontSize(12).opacity(0.6) }
      if (this.expanded) { Text(this.span.detail ?? '').fontSize(13) }
    }.width('100%').alignItems(HorizontalAlign.Start)
  }
}

@ComponentV2
struct CodeRunCard {
  @Param @Require item: pb.app.ICodeRunView;
  @Param @Require core: MusterCore;
  @Local expanded: boolean = false;
  build() {
    Column({ space: 8 }) {
      Button(`${this.item.run?.state ?? ''} · ${this.item.delivery ?? ''}`) // i18n: the core's state and delivery
        .buttonStyle(ButtonStyleMode.TEXTUAL).onClick((): void => { this.expanded = !this.expanded; })
      Text(this.item.run?.code ?? '').fontFamily('monospace').fontSize(12).maxLines(this.expanded ? 20 : 2)
      if (this.expanded) {
        if (this.item.run?.exitKnown) { Text($r('app.string.chat_exit_code', this.item.run?.exitCode ?? 0)).fontSize(12) }
        if (this.item.run?.truncated) { Text($r('app.string.chat_output_truncated')).fontSize(12) }
        Scroll() { Text(this.item.run?.output ?? '').fontSize(12).fontFamily('monospace').copyOption(CopyOptions.LocalDevice) }.constraintSize({ maxHeight: 180 })
        if (this.item.error) { Text(this.item.error ?? '').fontSize(12).fontColor(Color.Red) }
        if (this.item.canReturn) { Button($r('app.string.chat_return_result')).onClick((): void => { this.core.codeAction(pb.app.CodeAction.Action.RETURN, this.item.run?.id ?? ''); }) }
      }
    }.width(260).padding(12).borderRadius(14).backgroundColor($r('sys.color.comp_background_tertiary')).alignItems(HorizontalAlign.Start)
  }
}
