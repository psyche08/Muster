// The catalog, capabilities and action keys are projected by the shared core.
import { MusterCore, ViewModel, uint64 } from '../core/MusterCore';
import { DeviceTabs, ErrorLine, capitalized } from './Workspace';
import { AgentCreate } from './AgentCreate';
import { muster as pb } from '../proto/muster';

@ComponentV2
export struct AgentsView {
  @Param @Require core: MusterCore;
  @Param @Require vm: ViewModel;
  @Local refreshing: boolean = false;
  @Local createSheet: boolean = false;
  @Local desktop: boolean = false;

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
      AgentCreate({ core: this.core, agents: this.vm.agents, desktop: this.desktop,
        close: (): void => { this.createSheet = false; } })
    }
  }
  @Builder
  newSessionMenu() {
    Menu() {
      if (this.vm.agents?.createHosts?.length) {
        MenuItem({ content: 'New CLI session' }).enabled(!this.vm.agents?.creating)
          .onClick((): void => { this.desktop = false; this.createSheet = true; })
      }
      if (this.vm.agents?.nativeCreateHosts?.length) {
        MenuItem({ content: 'New desktop session' }).enabled(!this.vm.agents?.nativeCreating)
          .onClick((): void => { this.desktop = true; this.createSheet = true; })
      }
    }
  }

  @Builder
  header() {
    Row({ space: 8 }) {
      Text('Sessions').fontSize(28).fontWeight(FontWeight.Bold).layoutWeight(1)
      if (this.vm.agents?.createHosts?.length || this.vm.agents?.nativeCreateHosts?.length) {
        Button({ type: ButtonType.Normal }) {
          Row({ space: 6 }) {
            SymbolGlyph($r('sys.symbol.plus')).fontSize(15).fontColor([$r('sys.color.font_on_primary')])
            Text('New session').fontSize(14).fontWeight(FontWeight.Medium).fontColor($r('sys.color.font_on_primary'))
          }
        }.height(44).padding({ left: 14, right: 14 }).borderRadius(12)
          .backgroundColor($r('sys.color.font_primary')).accessibilityText('New session').bindMenu(this.newSessionMenu)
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
        Search({ value: this.vm.agents?.query ?? '', placeholder: 'Search titles and conversations' })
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
            ListItem() { Text(this.vm.agents?.query ? 'No matches' : 'No sessions').padding(16) }
          }
          if (this.vm.agents?.searchHasMore) {
            ListItem() {
              Button('Search more conversations').buttonStyle(ButtonStyleMode.TEXTUAL).enabled(!this.vm.agents?.searching)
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
                      toggleFamily: (): void => this.catalog(pb.app.AgentCatalogAction.Kind.TOGGLE_FAMILY, rowKey) })
                  }
                }
              }, (rowKey: string): string => rowKey)
              if (this.sectionsByKey.get(key)?.expanded && this.sectionsByKey.get(key)?.hasMore) {
                ListItem() {
                  Button(this.sectionsByKey.get(key)?.loadingMore ? 'Loading…' : 'Load more')
                    .buttonStyle(ButtonStyleMode.TEXTUAL).enabled(!this.sectionsByKey.get(key)?.loadingMore)
                    .onClick((): void => this.catalog(pb.app.AgentCatalogAction.Kind.LOAD_MORE, key))
                }
              }
            }
          }, (key: string): string => key)
        }.width('100%').height('100%').padding({ left: 16, right: 16 })
      }.layoutWeight(1).onRefreshing((): void => { this.core.openAgents(this.vm.agents?.deviceId ?? ''); this.refreshing = false; })
    }.width('100%').constraintSize({ maxWidth: 760 }).height('100%').bindSheet($$this.createSheet, this.form())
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
      .accessibilityText((this.section.title ?? '') + ', ' + (this.section.count ?? 0) + (this.section.expanded ? ', expanded' : ', collapsed'))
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

  private organize(row: pb.app.IAgentCatalogRow, action: pb.v1.AgentOrganizeRequest.Action): void {
    this.core.send({ agentOrganize: { rowKey: row.key, action: action } });
  }
  private actions(row: pb.app.IAgentCatalogRow): MenuElement[] {
    const items: MenuElement[] = [];
    if (row.canOrganize && !row.organizing) {
      items.push({ value: row.session?.pinned ? 'Unpin' : 'Pin', action: (): void =>
        this.organize(row, row.session?.pinned ? pb.v1.AgentOrganizeRequest.Action.UNPIN : pb.v1.AgentOrganizeRequest.Action.PIN) });
    }
    if (row.canArchive && !row.organizing) {
      items.push({ value: 'Archive', action: (): void => this.organize(row, pb.v1.AgentOrganizeRequest.Action.ARCHIVE) });
    }
    if (row.session?.parentSessionId) {
      items.push({ value: row.session.parentTitle || 'Parent conversation',
        action: (): void => this.core.openAgent(row.session?.parentSessionId ?? '', row.session?.deviceId ?? '') });
    }
    return items;
  }
  build() {
    Row() {
      if (this.row.session) {
        Column() {
          SessionRow({ session: this.row.session, source: this.row.sourceLabel ?? '', launch: this.row.launchLabel ?? '' })
        }.layoutWeight(1).onClick((): void => this.core.openAgent(this.row.session?.id ?? '', this.row.session?.deviceId ?? ''))
      }
      if (this.row.expandable) {
        Button({ type: ButtonType.Normal }) {
          SymbolGlyph(this.row.expanded ? $r('sys.symbol.chevron_down') : $r('sys.symbol.chevron_right')).fontSize(14)
            .fontColor([$r('sys.color.font_secondary')])
        }.width(44).height(44).padding(0).backgroundColor(Color.Transparent).accessibilityText(this.row.expanded ? 'Collapse children' : 'Expand children')
          .onClick((): void => this.toggleFamily())
      }
      if (this.actions(this.row).length > 0) {
        Button({ type: ButtonType.Normal }) {
          Text('···').fontSize(22).fontWeight(FontWeight.Bold).fontColor($r('sys.color.font_secondary'))
        }.width(44).height(44).padding(0).backgroundColor(Color.Transparent).accessibilityText('Session actions').bindMenu(this.actions(this.row))
      }
    }.width('100%').padding({ left: Math.min(this.row.depth ?? 0, 4) * 10 })
    .border({ width: { bottom: 0.5 }, color: $r('app.color.border') })
    .backgroundColor(this.selected ? $r('app.color.accent_soft') : Color.Transparent)
  }
}

@ComponentV2
export struct SessionRow {
  @Param @Require session: pb.v1.IAgentSession;
  /** How it was started (Desktop, CLI, …), as Rust labels it. */
  @Param launch: string = '';
  @Param source: string = '';

  build() {
    Column({ space: 4 }) {
      Text(this.session.title || this.session.id || '').fontSize(17).fontWeight(FontWeight.Medium)
        .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
      Row({ space: 6 }) {
        Text([this.source || this.session.deviceName || capitalized(this.session.provider ?? ''), this.launch]
          .filter((s: string): boolean => !!s).join(' · '))
          .fontSize(13).fontColor($r('sys.color.font_secondary')).maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis }).layoutWeight(1)
        StateBadge({ state: this.session.state ?? '', processAlive: this.session.processState === 'running' })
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

@ComponentV2
export struct StateBadge {
  @Param @Require state: string;
  @Param processAlive: boolean = false;

  build() {
    if (this.state === 'running') {
      Text('Working').fontSize(12).fontWeight(FontWeight.Medium).fontColor($r('sys.color.font_primary'))
    } else if (this.state === 'waiting_approval') {
      Text('Needs approval').fontSize(12).fontWeight(FontWeight.Medium).fontColor($r('app.color.accent'))
    } else if (this.state === 'idle' || this.state === 'ended') {
      Text(capitalized(this.state)).fontSize(12).fontColor($r('sys.color.font_secondary'))
    } else {
      Text(this.processAlive ? 'Unknown · process alive' : 'Unknown').fontSize(12).fontColor($r('sys.color.font_secondary'))
    }
  }
}

/** "now", "5 min. ago", "3 hr. ago", "2 days ago" or a date. */
export function relativeTime(unix: number): string {
  if (unix <= 0) return '';
  const seconds = Math.max(0, Math.floor(Date.now() / 1000) - unix);
  if (seconds < 60) return 'now';
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min. ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} hr. ago`;
  if (seconds < 7 * 86400) {
    const days = Math.floor(seconds / 86400);
    return days === 1 ? '1 day ago' : `${days} days ago`;
  }
  const d = new Date(unix * 1000);
  return `${d.getFullYear()}-${(d.getMonth() + 1).toString().padStart(2, '0')}-${d.getDate().toString().padStart(2, '0')}`;
}
