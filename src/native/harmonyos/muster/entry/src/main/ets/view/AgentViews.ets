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

  private catalog(kind: pb.app.AgentCatalogAction.Kind, value: string = ''): void {
    this.core.send({ agentCatalogAction: { kind: kind, value: value } });
  }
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
  @Builder
  form() {
    if (this.vm.agents) {
      AgentCreate({ core: this.core, agents: this.vm.agents, desktop: this.desktop,
        close: (): void => { this.createSheet = false; } })
    }
  }
  @Builder
  catalogRow(row: pb.app.IAgentCatalogRow) {
    Row() {
      if (row.session) {
        Column() {
          SessionRow({ session: row.session, source: row.sourceLabel ?? '', launch: row.launchLabel ?? '' })
        }.layoutWeight(1).onClick((): void => this.core.openAgent(row.session?.id ?? '', row.session?.deviceId ?? ''))
      }
      if (row.expandable) {
        Button(row.expanded ? '⌄' : '›').accessibilityText(row.expanded ? 'Collapse children' : 'Expand children')
          .onClick((): void => this.catalog(pb.app.AgentCatalogAction.Kind.TOGGLE_FAMILY, row.key ?? ''))
      }
      if (this.actions(row).length > 0) {
        Button('⋯').accessibilityText('Session actions').bindMenu(this.actions(row))
      }
    }.padding({ left: Math.min(row.depth ?? 0, 8) * 12, right: 8 })
    .backgroundColor(this.vm.screen === pb.app.Screen.CHAT && this.vm.chat?.session?.id === row.session?.id &&
      this.vm.chat?.deviceId === row.session?.deviceId ? $r('app.color.accent_soft') : Color.Transparent)
  }
  build() {
    Column() {
      DeviceTabs({ vm: this.vm, selected: this.vm.agents?.deviceId ?? '',
        select: (device: string): void => this.core.openAgents(device),
        details: (device: string): void => this.core.selectDevice(device) })
      Search({ value: this.vm.agents?.query ?? '', placeholder: 'Search titles and conversations' })
        .onChange((q: string): void => this.catalog(pb.app.AgentCatalogAction.Kind.SEARCH, q))
      Refresh({ refreshing: $$this.refreshing }) {
        List() {
          if (this.vm.agents?.createHosts?.length) {
            ListItem() {
              Button('New CLI session').enabled(!this.vm.agents?.creating)
                .onClick((): void => { this.desktop = false; this.createSheet = true; })
            }
          }
          if (this.vm.agents?.nativeCreateHosts?.length) {
            ListItem() {
              Button('New desktop session').enabled(!this.vm.agents?.nativeCreating)
                .onClick((): void => { this.desktop = true; this.createSheet = true; })
            }
          }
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
              Button('Search more conversations').enabled(!this.vm.agents?.searching)
                .onClick((): void => this.catalog(pb.app.AgentCatalogAction.Kind.SEARCH_MORE))
            }
          }
          Repeat<pb.app.IAgentCatalogSection>(this.vm.agents?.sections ?? []).each((section: RepeatItem<pb.app.IAgentCatalogSection>): void => {
            ListItemGroup() {
              ListItem() {
                Column() {
                  Text(`${section.item.expanded ? '⌄' : '›'}  ${section.item.title ?? ''} (${section.item.count ?? 0})`).fontWeight(FontWeight.Medium)
                  if (section.item.subtitle) { Text(section.item.subtitle).fontSize(12) }
                }.alignItems(HorizontalAlign.Start).width('100%').padding(12).enabled(!this.vm.agents?.query)
                  .onClick((): void => this.catalog(pb.app.AgentCatalogAction.Kind.TOGGLE_SECTION, section.item.key ?? ''))
              }
              Repeat<pb.app.IAgentCatalogRow>(section.item.rows ?? []).each((row: RepeatItem<pb.app.IAgentCatalogRow>): void => {
                ListItem() { this.catalogRow(row.item) }
              }).key((row: pb.app.IAgentCatalogRow): string => row.key ?? '')
              if (section.item.expanded && section.item.hasMore) {
                ListItem() {
                  Button(section.item.loadingMore ? 'Loading…' : 'Load more').enabled(!section.item.loadingMore)
                    .onClick((): void => this.catalog(pb.app.AgentCatalogAction.Kind.LOAD_MORE, section.item.key ?? ''))
                }
              }
            }
          }).key((section: pb.app.IAgentCatalogSection): string => section.key ?? '')
        }.width('100%').height('100%')
      }.layoutWeight(1).onRefreshing((): void => { this.core.openAgents(this.vm.agents?.deviceId ?? ''); this.refreshing = false; })
    }.width('100%').height('100%').bindSheet($$this.createSheet, this.form())
  }
}

@ComponentV2
export struct SessionRow {
  @Param @Require session: pb.v1.IAgentSession;
  /** How it was started (Desktop, CLI, …), as Rust labels it. */
  @Param launch: string = '';
  @Param source: string = '';

  build() {
    Column({ space: 3 }) {
      Row({ space: 8 }) {
        Text(capitalized(this.session.provider ?? ''))
          .fontSize(11).padding({ left: 6, right: 6, top: 2, bottom: 2 })
          .backgroundColor(this.session.provider === 'codex' ? '#261E88E5' : '#26FB8C00').borderRadius(8)
        Text(this.session.title || (this.session.id ?? '')).fontSize(16).fontWeight(FontWeight.Medium).maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis }).layoutWeight(1)
        Column({ space: 2 }) {
          StateBadge({ state: this.session.state ?? '' })
          if (this.session.processState === 'running' && this.session.state === 'unknown') {
            Text('process alive').fontSize(10).opacity(0.6)
          }
        }
        .alignItems(HorizontalAlign.End)
      }
      Row({ space: 6 }) {
        if (this.launch) {
          Text(this.launch).fontSize(10).fontWeight(FontWeight.Medium).opacity(0.8)
            .padding({ left: 5, right: 5 })
            .backgroundColor($r('sys.color.comp_background_secondary')).borderRadius(8)
        }
        if (this.source || this.session.deviceName) { Text(this.source || this.session.deviceName || '').fontSize(12).fontWeight(FontWeight.Medium) }
        Text(this.session.cwd ?? '').fontSize(12).opacity(0.7).maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis }).layoutWeight(1)
        Text(relativeTime(uint64(this.session.updatedUnix))).fontSize(12).opacity(0.7)
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%').padding({ left: 16, right: 16, top: 10, bottom: 10 })
  }
}

@ComponentV2
export struct StateBadge {
  @Param @Require state: string;

  build() {
    if (this.state === 'running') {
      Text('● working').fontSize(11).fontColor('#43A047')
    } else if (this.state === 'waiting_approval') {
      Text('✋ needs you').fontSize(11).fontColor('#FB8C00')
    } else if (this.state === 'idle' || this.state === 'ended') {
      Text(this.state).fontSize(11).opacity(0.6)
    } else {
      Text('unknown').fontSize(11).opacity(0.6)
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
