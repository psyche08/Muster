// The catalog, capabilities and action keys are projected by the shared core.
import { MusterCore, ViewModel, uint64 } from '../core/MusterCore';
import { DeviceTabs, ErrorLine } from './Workspace';
import { NewSessionForm } from './NewSessionForm';
import { muster as pb } from '../proto/muster';

@ComponentV2
export struct AgentsView {
  @Param @Require core: MusterCore;
  @Param @Require vm: ViewModel;
  @Local refreshing: boolean = false;
  /** The new-session form is open (ADR 0020). */
  @Local creating: boolean = false;

  // ListItem builds its content lazily. Look up the current projection by key so a
  // reused list item observes the new snapshot after a disclosure or host update.
  @Computed
  get sectionsByKey(): Map<string, pb.app.IAgentCatalogSection> {
    const sections = new Map<string, pb.app.IAgentCatalogSection>();
    for (const section of this.vm.agents?.sections ?? []) sections.set(section.key ?? '', section);
    return sections;
  }

  @Computed
  get rowsByKey(): Map<string, pb.app.IAgentCatalogRow> {
    const rows = new Map<string, pb.app.IAgentCatalogRow>();
    for (const section of this.vm.agents?.sections ?? []) {
      for (const row of section.rows ?? []) rows.set(row.key ?? '', row);
    }
    return rows;
  }

  private catalog(kind: pb.app.AgentCatalogAction.Kind, value: string = ''): void {
    this.core.send({ agentCatalogAction: { kind: kind, value: value } });
  }
  @Builder
  form() {
    if (this.vm.agents) {
      NewSessionForm({ core: this.core, agents: this.vm.agents, close: (): void => { this.creating = false; } })
    }
  }

  /** One entry for every provider a device offers, CLI or desktop app (ADR 0020). */
  @Builder
  header() {
    Row({ space: 8 }) {
      Text($r('app.string.agents_sessions')).fontSize(28).fontWeight(FontWeight.Bold).layoutWeight(1)
      if ((this.vm.agents?.newSession?.devices ?? []).length > 0) {
        Button({ type: ButtonType.Normal }) {
          Row({ space: 6 }) {
            SymbolGlyph($r('sys.symbol.plus')).fontSize(15).fontColor([$r('sys.color.font_on_primary')])
            Text(this.vm.agents?.newSession?.creating ? $r('app.string.agents_creating_session') : $r('app.string.agents_new_session'))
              .fontSize(14).fontWeight(FontWeight.Medium).fontColor($r('sys.color.font_on_primary'))
          }
        }.height(44).padding({ left: 14, right: 14 }).borderRadius(12)
          .backgroundColor($r('sys.color.font_primary'))
          .accessibilityText(this.vm.agents?.newSession?.creating ? $r('app.string.agents_creating_session_a11y') :
            $r('app.string.agents_new_session'))
          .enabled(!this.vm.agents?.newSession?.creating).opacity(this.vm.agents?.newSession?.creating ? 0.5 : 1)
          .onClick((): void => { this.creating = true; })
      }
    }.width('100%').padding({ left: 16, right: 16, top: 8, bottom: 4 })
  }

  build() {
    Column() {
      this.header()
      DeviceTabs({ vm: this.vm, selected: this.vm.agents?.deviceId ?? '',
        select: (device: string): void => this.core.openAgents(device),
        details: (device: string): void => this.core.selectDevice(device) })
      Column() {
        Search({ value: this.vm.agents?.query ?? '', placeholder: $r('app.string.agents_search') })
          .onChange((q: string): void => this.catalog(pb.app.AgentCatalogAction.Kind.SEARCH, q))
          .height(40).borderRadius(10)
      }.width('100%').padding({ left: 16, right: 16, bottom: 10 })
      Refresh({ refreshing: $$this.refreshing }) {
        List() {
          ForEach((this.vm.agents?.errors ?? []).concat(this.vm.agents?.searchNotices ?? []), (error: string): void => {
            ListItem() { ErrorLine(error) }
          })
          if (this.vm.agents?.loading || this.vm.agents?.searching) {
            ListItem() { LoadingProgress().width(32).height(32).margin(12) }
          } else if (!(this.vm.agents?.sections ?? []).some((s): boolean => (s.count ?? 0) > 0)) {
            ListItem() {
              Text(this.vm.agents?.query ? $r('app.string.common_no_matches') : $r('app.string.agents_no_sessions')).padding(16)
            }
          }
          if (this.vm.agents?.searchHasMore) {
            ListItem() {
              Button($r('app.string.agents_search_more')).buttonStyle(ButtonStyleMode.TEXTUAL).enabled(!this.vm.agents?.searching)
                .onClick((): void => this.catalog(pb.app.AgentCatalogAction.Kind.SEARCH_MORE))
            }
          }
          ForEach(Array.from(this.sectionsByKey.keys()), (key: string): void => {
            ListItemGroup() {
              ListItem() {
                if (this.sectionsByKey.has(key)) {
                  CatalogSectionHeader({ section: this.sectionsByKey.get(key)!, toggleEnabled: !this.vm.agents?.query,
                    toggle: (): void => this.catalog(pb.app.AgentCatalogAction.Kind.TOGGLE_SECTION, key) })
                }
              }
              ForEach((this.sectionsByKey.get(key)?.rows ?? []).map((row): string => row.key ?? ''), (rowKey: string): void => {
                ListItem() {
                  if (this.rowsByKey.has(rowKey)) {
                    CatalogSessionRow({ core: this.core, row: this.rowsByKey.get(rowKey)!,
                      selected: this.vm.screen === pb.app.Screen.CHAT && this.vm.chat?.session?.id === this.rowsByKey.get(rowKey)?.session?.id &&
                        this.vm.chat?.deviceId === this.rowsByKey.get(rowKey)?.session?.deviceId,
                      toggleFamily: (): void => this.catalog(pb.app.AgentCatalogAction.Kind.TOGGLE_FAMILY, rowKey),
                      endProcessOffered: (key: string): boolean => this.rowsByKey.get(key)?.canEndProcess === true })
                  }
                }
              }, (rowKey: string): string => rowKey)
              if (this.sectionsByKey.get(key)?.expanded && this.sectionsByKey.get(key)?.hasMore) {
                ListItem() {
                  Button(this.sectionsByKey.get(key)?.loadingMore ? $r('app.string.common_loading') : $r('app.string.common_load_more'))
                    .buttonStyle(ButtonStyleMode.TEXTUAL).enabled(!this.sectionsByKey.get(key)?.loadingMore)
                    .onClick((): void => this.catalog(pb.app.AgentCatalogAction.Kind.LOAD_MORE, key))
                }
              }
            }
          }, (key: string): string => key)
        }.width('100%').height('100%').padding({ left: 16, right: 16 })
      }.layoutWeight(1).onRefreshing((): void => { this.core.openAgents(this.vm.agents?.deviceId ?? ''); this.refreshing = false; })
    }.width('100%').constraintSize({ maxWidth: 760 }).height('100%').bindSheet($$this.creating, this.form())
  }
}

@ComponentV2
struct CatalogSectionHeader {
  @Param @Require section: pb.app.IAgentCatalogSection;
  @Param toggleEnabled: boolean = true;
  @Event toggle: () => void = () => {};

  build() {
    Row({ space: 8 }) {
      SymbolGlyph(this.section.expanded ? $r('sys.symbol.chevron_down') : $r('sys.symbol.chevron_right'))
        .fontSize(12).fontColor([$r('sys.color.font_secondary')])
      Column({ space: 2 }) {
        Text(this.section.title ?? '').fontSize(16).fontWeight(FontWeight.Bold)
        if (this.section.subtitle) { Text(this.section.subtitle).fontSize(12).fontColor($r('sys.color.font_secondary')) }
      }.alignItems(HorizontalAlign.Start).layoutWeight(1)
      Text((this.section.count ?? 0).toString()).fontSize(13).fontColor($r('sys.color.font_secondary'))
    }.width('100%').constraintSize({ minHeight: 44 }).padding({ left: 12, right: 14, top: 6, bottom: 6 })
      .backgroundColor($r('app.color.composer')).borderRadius(10)
      .accessibilityText(this.section.expanded ?
        $r('app.string.agents_section_expanded_a11y', this.section.title ?? '', this.section.count ?? 0) :
        $r('app.string.agents_section_collapsed_a11y', this.section.title ?? '', this.section.count ?? 0))
      .enabled(this.toggleEnabled)
      .onClick((): void => this.toggle())
  }
}

@ComponentV2
struct CatalogSessionRow {
  @Param @Require core: MusterCore;
  @Param @Require row: pb.app.IAgentCatalogRow;
  @Param selected: boolean = false;
  @Event toggleFamily: () => void = () => {};
  /** Whether the catalog on screen still offers End process for a row key. */
  @Event endProcessOffered: (key: string) => boolean = (): boolean => false;

  private organize(row: pb.app.IAgentCatalogRow, action: pb.v1.AgentOrganizeRequest.Action): void {
    this.core.send({ agentOrganize: { rowKey: row.key, action: action } });
  }
  private actions(row: pb.app.IAgentCatalogRow): MenuElement[] {
    const items: MenuElement[] = [];
    if (row.canOrganize && !row.organizing) {
      items.push({ value: row.session?.pinned ? $r('app.string.agents_unpin') : $r('app.string.agents_pin'), action: (): void =>
        this.organize(row, row.session?.pinned ? pb.v1.AgentOrganizeRequest.Action.UNPIN : pb.v1.AgentOrganizeRequest.Action.PIN) });
    }
    if (row.canArchive && !row.organizing) {
      items.push({ value: $r('app.string.agents_archive'),
        action: (): void => this.organize(row, pb.v1.AgentOrganizeRequest.Action.ARCHIVE) });
    }
    if (row.session?.parentSessionId) {
      items.push({ value: row.session.parentTitle || $r('app.string.agents_parent_conversation'),
        action: (): void => this.core.openAgent(row.session?.parentSessionId ?? '', row.session?.deviceId ?? '') });
    }
    // Rust offers End process only for a row whose host says End would act
    // now (ADR 0008).
    if (row.canEndProcess === true) {
      items.push({ value: $r('app.string.agents_end_process'), action: (): void =>
        confirmEndProcess(this.getUIContext(), row.key ?? '', (key: string): boolean => this.endProcessOffered(key),
          (key: string): void => this.core.agentEndProcess(key)) });
    }
    return items;
  }
  build() {
    Row() {
      if (this.row.session) {
        Column() {
          SessionRow({ session: this.row.session, row: this.row })
        }.layoutWeight(1).onClick((): void => this.core.openAgent(this.row.session?.id ?? '', this.row.session?.deviceId ?? ''))
      }
      if (this.row.expandable) {
        Button({ type: ButtonType.Normal }) {
          SymbolGlyph(this.row.expanded ? $r('sys.symbol.chevron_down') : $r('sys.symbol.chevron_right')).fontSize(14)
            .fontColor([$r('sys.color.font_secondary')])
        }.width(44).height(44).padding(0).backgroundColor(Color.Transparent)
          .accessibilityText(this.row.expanded ? $r('app.string.agents_collapse_children') : $r('app.string.agents_expand_children'))
          .onClick((): void => this.toggleFamily())
      }
      if (this.actions(this.row).length > 0) {
        Button({ type: ButtonType.Normal }) {
          Text('···').fontSize(22).fontWeight(FontWeight.Bold).fontColor($r('sys.color.font_secondary')) // i18n: symbol
        }.width(44).height(44).padding(0).backgroundColor(Color.Transparent)
          .accessibilityText($r('app.string.agents_session_actions')).bindMenu(this.actions(this.row))
      }
    }.width('100%').padding({ left: Math.min(this.row.depth ?? 0, 4) * 10 })
    .border({ width: { bottom: 0.5 }, color: $r('app.color.border') })
    .backgroundColor(this.selected ? $r('app.color.accent_soft') : Color.Transparent)
  }
}

/**
 * End process asks first, with Cancel as the default (ADR 0008). It sends
 * the row key captured when the question opened, and only while `offered`
 * says the screen still offers that key (ADR 0019); Rust and the host check
 * again before anything is signalled.
 */
export function confirmEndProcess(ui: UIContext, key: string, offered: (key: string) => boolean,
  end: (key: string) => void): void {
  if (key === '') return;
  ui.showAlertDialog({
    title: $r('app.string.agents_end_process_title'),
    message: $r('app.string.agents_end_process_message'),
    primaryButton: { value: $r('app.string.common_cancel'), defaultFocus: true, action: (): void => {} },
    secondaryButton: { value: $r('app.string.agents_end_process'), fontColor: '#C62828',
      action: (): void => {
        if (offered(key)) end(key);
      } },
  });
}

@ComponentV2
export struct SessionRow {
  @Param @Require session: pb.v1.IAgentSession;
  @Param @Require row: pb.app.IAgentCatalogRow;

  build() {
    Column({ space: 4 }) {
      Text(this.session.title || this.session.id || '').fontSize(17).fontWeight(FontWeight.Medium)
        .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
      Row({ space: 6 }) {
        Text([this.row.launchLabel ?? '', this.row.sourceLabel ?? '']
          .filter((s: string): boolean => !!s).join(' · '))
          .fontSize(13).fontColor($r('sys.color.font_secondary')).maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis }).layoutWeight(1)
        ActivityBadge({ activity: this.row.activity ?? '', hint: this.row.activityHint ?? '' })
      }
      Row({ space: 8 }) {
        Text(this.session.cwd ?? '').fontSize(12).fontColor($r('sys.color.font_secondary')).maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis }).ellipsisMode(EllipsisMode.CENTER).layoutWeight(1)
        Text(relativeTime(uint64(this.session.updatedUnix))).fontSize(12).fontColor($r('sys.color.font_secondary'))
      }
      if (this.session.searchSnippet) {
        Text(this.session.searchSnippet).fontSize(14).maxLines(3).textOverflow({ overflow: TextOverflow.Ellipsis })
      }
    }.alignItems(HorizontalAlign.Start).width('100%').padding({ left: 8, top: 10, bottom: 10 })
  }
}

/** Labels for the core's activity ids (`AgentCatalogRow.activity`); the hint beside them is Rust's. */
const activityLabels = new Map<string, Resource>([
  ['active', $r('app.string.activity_active')],
  ['waiting_approval', $r('app.string.activity_waiting_approval')],
  ['completed', $r('app.string.activity_completed')],
  ['interrupted', $r('app.string.activity_interrupted')],
  ['failed', $r('app.string.activity_failed')],
  ['idle', $r('app.string.activity_idle')],
  ['ended', $r('app.string.activity_ended')],
  ['unconfirmed', $r('app.string.activity_unconfirmed')]
]);

@ComponentV2
struct ActivityBadge {
  @Param @Require activity: string;
  @Param @Require hint: string;

  build() {
    Text(activityLabels.get(this.activity) ?? $r('app.string.common_unknown')).fontSize(12)
      .fontColor(this.activity === 'active' ? $r('sys.color.font_emphasize') :
        (this.activity === 'waiting_approval' || this.activity === 'failed' ? $r('app.color.accent') : $r('sys.color.font_secondary')))
      .accessibilityDescription(this.hint)
  }
}

/** "now", "5 min. ago", "3 hr. ago", "2 days ago" or a date. */
export function relativeTime(unix: number): ResourceStr {
  if (unix <= 0) return '';
  const seconds = Math.max(0, Math.floor(Date.now() / 1000) - unix);
  if (seconds < 60) return $r('app.string.time_now');
  if (seconds < 3600) return $r('app.string.time_minutes_ago', Math.floor(seconds / 60));
  if (seconds < 86400) return $r('app.string.time_hours_ago', Math.floor(seconds / 3600));
  if (seconds < 7 * 86400) {
    const days = Math.floor(seconds / 86400);
    return days === 1 ? $r('app.string.time_one_day_ago') : $r('app.string.time_days_ago', days);
  }
  const d = new Date(unix * 1000);
  return `${d.getFullYear()}-${(d.getMonth() + 1).toString().padStart(2, '0')}-${d.getDate().toString().padStart(2, '0')}`; // i18n: ISO date
}
