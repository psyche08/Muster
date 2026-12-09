// The tabs above the lists: which workspace (Chat, Agents, Terminals) and,
// within Agents and Terminals, which device. The core owns both choices;
// these only render them and send the intent.
import { MusterCore, ViewModel } from '../core/MusterCore';
import { plain, str } from '../core/Strings';
import { muster as pb } from '../proto/muster';

/** The tab the core says the screen belongs to (Home counts as Agents). */
function selectedWorkspace(vm: ViewModel): pb.app.Screen {
  const workspace = vm.workspace ?? pb.app.Screen.HOME;
  return workspace === pb.app.Screen.REMOTE || workspace === pb.app.Screen.DESKTOP_CHATS || workspace === pb.app.Screen.TERMINALS
    ? workspace : pb.app.Screen.AGENTS;
}

class WorkspaceTab {
  label: Resource;
  screen: pb.app.Screen;
  constructor(label: Resource, screen: pb.app.Screen) { this.label = label; this.screen = screen; }
}

const workspaceTabs: WorkspaceTab[] = [
  new WorkspaceTab($r('app.string.workspace_agents'), pb.app.Screen.AGENTS),
  new WorkspaceTab($r('app.string.workspace_terminals'), pb.app.Screen.TERMINALS),
  new WorkspaceTab($r('app.string.workspace_remote'), pb.app.Screen.REMOTE),
];

@ComponentV2
export struct WorkspaceSwitcher {
  @Param @Require core: MusterCore;
  @Param @Require vm: ViewModel;

  private open(screen: pb.app.Screen): void {
    if (screen === pb.app.Screen.REMOTE) {
      this.core.send({ openRemote: {} });
    } else if (screen === pb.app.Screen.DESKTOP_CHATS) {
      this.core.openDesktopChats();
    } else if (screen === pb.app.Screen.TERMINALS) {
      this.core.openTerminals(this.vm.agents?.deviceId || '*');
    } else {
      this.core.openAgents(this.vm.terminals?.deviceId || '*');
    }
  }

  build() {
    Row() {
      ForEach(workspaceTabs, (tab: WorkspaceTab): void => {
        Text(tab.label)
          .fontSize(14).fontWeight(FontWeight.Medium).textAlign(TextAlign.Center)
          .padding({ left: 12, right: 12, top: 6, bottom: 6 }).borderRadius(14)
          .fontColor(selectedWorkspace(this.vm) === tab.screen ? $r('sys.color.font_primary') : $r('sys.color.font_secondary'))
          .backgroundColor(selectedWorkspace(this.vm) === tab.screen ? $r('sys.color.comp_background_primary') : Color.Transparent)
          .accessibilityText(tab.label)
          .accessibilitySelected(selectedWorkspace(this.vm) === tab.screen)
          .onClick((): void => { if (selectedWorkspace(this.vm) !== tab.screen) this.open(tab.screen); })
      }, (tab: WorkspaceTab): string => `${tab.screen}`)
    }
    .padding(2).borderRadius(16).backgroundColor($r('sys.color.comp_background_tertiary'))
  }
}

const ONLINE_DOT = '#43A047';
const OFFLINE_DOT = '#66999999';

/** The "All devices" legend, drawn as a 2×2 grid: the system symbols have no plain one. */
@Builder
function AllDevicesGlyph(color: ResourceColor) {
  Column({ space: 2 }) {
    Row({ space: 2 }) {
      Row().width(5).height(5).borderRadius(1.5).backgroundColor(color)
      Row().width(5).height(5).borderRadius(1.5).backgroundColor(color)
    }
    Row({ space: 2 }) {
      Row().width(5).height(5).borderRadius(1.5).backgroundColor(color)
      Row().width(5).height(5).borderRadius(1.5).backgroundColor(color)
    }
  }
}

/**
 * The device switcher above Agents and Terminals (ADR 0389). Rust orders
 * `ViewModel.device_picker` (this device, online, offline) and says when
 * there are too many for chips: then the row shows "All devices", the
 * chosen device and a button with the online count that opens a searchable
 * list. A long press opens a device's details.
 */
@ComponentV2
export struct DeviceTabs {
  @Param @Require vm: ViewModel;
  @Param @Require selected: string;
  @Param @Require select: (device: string) => void;
  @Param @Require details: (device: string) => void;
  @Local listing: boolean = false;

  private picker(): pb.app.IDevicePickerView { return this.vm.devicePicker ?? pb.app.DevicePickerView.create(); }
  private overflow(): boolean { return this.picker().overflow === true; }
  private current(): pb.app.IDeviceChoice | undefined {
    return (this.picker().devices ?? []).find((d: pb.app.IDeviceChoice): boolean => d.deviceId === this.selected);
  }

  build() {
    Row({ space: 8 }) {
      Scroll() {
        Row({ space: 8 }) {
          // With many devices and one chosen, "All devices" shrinks to its
          // icon so the chosen device and the list button both fit.
          this.chip($r('app.string.devices_all'), '*', false, false, this.overflow() && this.current() !== undefined)
          if (this.overflow()) {
            if (this.current() !== undefined) {
              this.chip(this.current()?.name ?? '', this.selected, true, this.current()?.online === true, false)
            }
          } else {
            ForEach(this.picker().devices ?? [], (choice: pb.app.IDeviceChoice): void => {
              this.chip(choice.name ?? '', choice.deviceId ?? '', true, choice.online === true, false)
            }, (choice: pb.app.IDeviceChoice): string => JSON.stringify([choice.deviceId, choice.name, choice.online === true]))
          }
        }
        .padding({ left: 12, right: this.overflow() ? 0 : 12, top: 8, bottom: 8 })
      }
      .scrollable(ScrollDirection.Horizontal).scrollBar(BarState.Off).align(Alignment.Start).layoutWeight(1)
      if (this.overflow()) {
        Button({ type: ButtonType.Normal }) {
          Row({ space: 4 }) {
            Text(`${this.picker().online ?? 0}/${(this.picker().devices ?? []).length}`) // i18n: online/total counts
              .fontSize(14).fontWeight(FontWeight.Medium).fontColor($r('sys.color.font_primary'))
            SymbolGlyph($r('sys.symbol.chevron_down')).fontSize(12).fontColor([$r('sys.color.font_secondary')])
          }
        }
        .height(34).padding({ left: 12, right: 10 }).borderRadius(17)
        .backgroundColor($r('sys.color.comp_background_tertiary'))
        .accessibilityText($r('app.string.devices_choose_a11y', this.picker().online ?? 0, (this.picker().devices ?? []).length))
        .onClick((): void => { this.listing = true; })
        .bindSheet($$this.listing, this.deviceList(), { height: '70%', title: { title: $r('app.string.devices_title') } })
      }
    }
    .width('100%').padding({ right: this.overflow() ? 12 : 0 }).flexShrink(0)
  }

  @Builder
  deviceList() {
    DevicePickerList({ picker: this.picker(), selected: this.selected,
      choose: (device: string): void => { this.listing = false; this.select(device); },
      details: (device: string): void => { this.listing = false; this.details(device); } })
  }

  @Builder
  chip(name: ResourceStr, id: string, dot: boolean, online: boolean, compact: boolean) {
    Row({ space: 6 }) {
      if (id === '*') {
        AllDevicesGlyph(this.selected === id ? Color.White : $r('sys.color.font_primary'))
      }
      if (!compact) {
        Text(name).fontSize(14).fontWeight(FontWeight.Medium).maxLines(1)
          .fontColor(this.selected === id ? Color.White : $r('sys.color.font_primary'))
      }
      if (dot) {
        Row().width(6).height(6).borderRadius(3)
          .backgroundColor(online ? ONLINE_DOT : (this.selected === id ? '#B3FFFFFF' : OFFLINE_DOT))
      }
    }
    .padding({ left: 12, right: 12, top: 7, bottom: 7 }).borderRadius(16)
    .backgroundColor(this.selected === id ? $r('app.color.accent') : $r('sys.color.comp_background_tertiary'))
    .accessibilityText(plain(name))
    .accessibilitySelected(this.selected === id)
    .onClick((): void => { this.select(id); })
    .gesture(LongPressGesture().onAction((): void => { if (id !== '*') this.details(id); }))
  }
}

/** Every device, searchable by name or status, online ones first (Rust's order). */
@ComponentV2
struct DevicePickerList {
  @Param @Require picker: pb.app.IDevicePickerView;
  @Param @Require selected: string;
  @Event choose: (device: string) => void = (): void => {};
  @Event details: (device: string) => void = (): void => {};
  @Local query: string = '';

  private matches(): pb.app.IDeviceChoice[] {
    const q = this.query.trim().toLowerCase();
    const all = this.picker.devices ?? [];
    if (q === '') return all;
    return all.filter((d: pb.app.IDeviceChoice): boolean =>
      (d.name ?? '').toLowerCase().includes(q) || (d.detail ?? '').toLowerCase().includes(q));
  }
  private online(): pb.app.IDeviceChoice[] { return this.matches().filter((d: pb.app.IDeviceChoice): boolean => d.online === true); }
  private offline(): pb.app.IDeviceChoice[] { return this.matches().filter((d: pb.app.IDeviceChoice): boolean => d.online !== true); }

  build() {
    Column() {
      Search({ value: this.query, placeholder: $r('app.string.devices_search') })
        .onChange((q: string): void => { this.query = q; })
        .height(40).borderRadius(10).margin({ left: 16, right: 16, bottom: 8 })
      List() {
        if (this.query === '') {
          ListItem() {
            this.row(str($r('app.string.devices_all')), str($r('app.string.devices_all_detail')), '*', false, false)
          }
        }
        if (this.online().length > 0) {
          ListItem() { SectionHeader($r('app.string.devices_online_count', this.online().length)) }
          ForEach(this.online(), (choice: pb.app.IDeviceChoice): void => {
            ListItem() { this.row(choice.name ?? '', choice.detail ?? '', choice.deviceId ?? '', true, true) }
          }, (choice: pb.app.IDeviceChoice): string => `online-${choice.deviceId}-${choice.name}-${choice.detail}`)
        }
        if (this.offline().length > 0) {
          ListItem() { SectionHeader($r('app.string.devices_offline_count', this.offline().length)) }
          ForEach(this.offline(), (choice: pb.app.IDeviceChoice): void => {
            ListItem() { this.row(choice.name ?? '', choice.detail ?? '', choice.deviceId ?? '', true, false) }
          }, (choice: pb.app.IDeviceChoice): string => `offline-${choice.deviceId}-${choice.name}-${choice.detail}`)
        }
        if (this.matches().length === 0) {
          ListItem() {
            Text($r('app.string.devices_no_match', this.query.trim())).fontSize(14).fontColor($r('sys.color.font_secondary')).padding(16)
          }
        }
      }
      .width('100%').layoutWeight(1)
    }
    .width('100%').height('100%')
  }

  @Builder
  row(name: string, detail: string, id: string, dot: boolean, online: boolean) {
    Row({ space: 12 }) {
      Stack() {
        if (dot) {
          Row().width(8).height(8).borderRadius(4).backgroundColor(online ? ONLINE_DOT : OFFLINE_DOT)
        } else {
          AllDevicesGlyph($r('sys.color.font_primary'))
        }
      }
      .width(22)
      Column({ space: 2 }) {
        Text(name).fontSize(16).maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis })
          .fontColor(dot && !online ? $r('sys.color.font_secondary') : $r('sys.color.font_primary'))
        Text(detail).fontSize(12).fontColor($r('sys.color.font_secondary')).maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis })
      }
      .alignItems(HorizontalAlign.Start).layoutWeight(1)
      if (this.selected === id) {
        SymbolGlyph($r('sys.symbol.checkmark')).fontSize(16).fontColor([$r('app.color.accent')])
      }
    }
    .width('100%').constraintSize({ minHeight: 48 }).padding({ left: 16, right: 16, top: 6, bottom: 6 })
    .accessibilityText(name).accessibilityDescription(detail)
    .accessibilitySelected(this.selected === id)
    .onClick((): void => { this.choose(id); })
    .gesture(LongPressGesture().onAction((): void => { if (id !== '*') this.details(id); }))
  }
}

/** The first letter in upper case: "codex" → "Codex". */
export function capitalized(text: string): string {
  return text.length === 0 ? text : text.charAt(0).toUpperCase() + text.substring(1);
}

/** A byte count as "512 B", "1.5 KB" or "2.0 MB"; the units read the same in both languages. */
export function bytesText(v: number): string {
  if (v < 1024) return `${v} B`; // i18n: unit symbol
  if (v < 1024 * 1024) return `${(v / 1024).toFixed(1)} KB`; // i18n: unit symbol
  return `${(v / 1024 / 1024).toFixed(1)} MB`; // i18n: unit symbol
}

/** A caption row inside a list, like a section header. */
@Builder
export function SectionHeader(title: ResourceStr) {
  Text(title).fontSize(13).opacity(0.7).padding({ left: 16, right: 16, top: 12, bottom: 4 })
}

/** A transport or read error shown inline above a list. */
@Builder
export function ErrorLine(text: string) {
  Row({ space: 8 }) {
    SymbolGlyph($r('sys.symbol.exclamationmark_triangle')).fontSize(14).fontColor([$r('sys.color.font_secondary')])
    Text(text).fontSize(12).fontColor($r('sys.color.font_secondary')).layoutWeight(1)
  }
  .width('100%').padding({ left: 16, right: 16, top: 6, bottom: 6 })
}
