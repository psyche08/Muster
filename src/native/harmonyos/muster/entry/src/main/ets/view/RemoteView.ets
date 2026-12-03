import { util } from '@kit.ArkTS';
import { MusterCore } from '../core/MusterCore';
import { muster as pb } from '../proto/muster';
import { RemoteSurface } from './RemoteSurface';

@ComponentV2
export struct RemoteView {
  @Param @Require core: MusterCore;
  @Param @Require workspace: pb.app.IRemoteWorkspaceView;
  @Local settingsOpen: boolean = false;
  @Local editing: boolean = false;
  @Local text: string = '';

  private disconnect(): void {
    this.core.send({ endDesktopSession: this.workspace.selectedDevice ?? '' });
  }
  private sendKey(key: pb.v1.DesktopKeyboard.Key): void {
    this.core.send({ desktopSession: { device: this.workspace.selectedDevice, keyboard: { session: this.workspace.nativeSession, key: key } } });
  }
  private canSend(): boolean {
    return this.text.length > 0 && new util.TextEncoder().encodeInto(this.text).length <= 512 && !/[\u0000-\u001f\u007f-\u009f]/.test(this.text);
  }
  private sendText(): void {
    if (!this.canSend()) return;
    this.core.send({ desktopSession: { device: this.workspace.selectedDevice, keyboard: { session: this.workspace.nativeSession, text: this.text } } });
    this.text = '';
  }
  @Computed
  get sessionId(): string { return this.workspace.nativeSession?.toString() ?? ''; }

  @Monitor('sessionId')
  sessionChanged(): void { this.editing = false; this.text = ''; }
  @Builder
  settings() {
    if (this.workspace.settings) {
      RemoteSettings({ settings: this.workspace.settings, save: (draft: pb.v1.IDesktopStreamSettings): void => {
        this.core.send({ setDesktopStreamSettings: draft }); this.settingsOpen = false;
      }, close: (): void => { this.settingsOpen = false; } })
    }
  }
  @Builder
  iconButton(label: string, icon: Resource, tint: ResourceColor, background: ResourceColor, action: () => void) {
    Button({ type: ButtonType.Normal }) {
      SymbolGlyph(icon).fontSize(20).fontColor([tint])
    }.width(44).height(44).padding(0).borderRadius(12).backgroundColor(background)
      .accessibilityText(label).onClick(action)
  }

  @Builder
  desktop(device: pb.app.IRemoteDevice) {
    Button({ type: ButtonType.Normal }) {
      Row({ space: 14 }) {
        Stack() {
          SymbolGlyph($r('sys.symbol.computer')).fontSize(23).fontColor([$r('sys.color.font_primary')])
        }.width(44).height(44).borderRadius(12).backgroundColor($r('sys.color.comp_background_primary'))
        Column({ space: 3 }) {
          Text(device.name || 'Desktop').fontSize(17).fontWeight(FontWeight.Medium)
            .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
          Text(device.connected ? 'Online' : 'Offline').fontSize(13).fontColor($r('sys.color.font_secondary'))
        }.alignItems(HorizontalAlign.Start).layoutWeight(1)
        if (device.deviceId === this.workspace.selectedDevice) {
          SymbolGlyph($r('sys.symbol.checkmark_circle_fill')).fontSize(21).fontColor([$r('app.color.accent')])
        }
      }.width('100%').padding(14)
    }.width('100%').height('auto').padding(0).borderRadius(16)
      .backgroundColor(device.deviceId === this.workspace.selectedDevice ? $r('app.color.accent_faint') : $r('app.color.composer'))
      .border({ width: 1, color: device.deviceId === this.workspace.selectedDevice ? $r('app.color.accent') : $r('app.color.border') })
      .accessibilityText((device.name || 'Desktop') + (device.connected ? ', online' : ', offline'))
      .accessibilitySelected(device.deviceId === this.workspace.selectedDevice)
      .onClick((): void => this.core.send({ openRemote: { deviceId: device.deviceId } }))
  }

  @Builder
  launcher() {
    Scroll() {
      Column({ space: 16 }) {
        Row({ space: 12 }) {
          Text('Remote desktop').fontSize(30).fontWeight(FontWeight.Bold).layoutWeight(1)
          this.iconButton('Stream settings', $r('sys.symbol.gearshape'), $r('sys.color.font_primary'),
            $r('app.color.composer'), (): void => { this.settingsOpen = true; })
        }.width('100%').margin({ bottom: 12 })
        Text('Paired desktops').fontSize(15).fontWeight(FontWeight.Medium).fontColor($r('sys.color.font_secondary'))
        if (this.workspace.devices?.length) {
          Column({ space: 8 }) {
            Repeat<pb.app.IRemoteDevice>(this.workspace.devices ?? []).each((device: RepeatItem<pb.app.IRemoteDevice>): void => {
              this.desktop(device.item)
            }).key((d: pb.app.IRemoteDevice): string => d.deviceId ?? '')
          }.width('100%')
          Button({ type: ButtonType.Normal }) {
            Row({ space: 10 }) {
              Text('Connect').fontSize(16).fontWeight(FontWeight.Medium).fontColor($r('sys.color.font_on_primary'))
              SymbolGlyph($r('sys.symbol.arrow_right')).fontSize(16).fontColor([$r('sys.color.font_on_primary')])
            }
          }.width('100%').height(48).borderRadius(12).backgroundColor($r('sys.color.font_primary'))
            .accessibilityText('Connect').enabled(this.workspace.canConnect === true)
            .onClick((): void => this.core.send({ desktopSession: { device: this.workspace.selectedDevice, viewNative: 1 } }))
        } else {
          Text('No paired desktops').fontSize(16).fontColor($r('sys.color.font_secondary'))
            .width('100%').padding(20).borderRadius(16).backgroundColor($r('app.color.composer'))
        }
      }.width('100%').constraintSize({ maxWidth: 560 }).padding({ left: 20, right: 20, top: 28, bottom: 24 })
        .alignItems(HorizontalAlign.Start)
    }.width('100%').height('100%').align(Alignment.Top)
  }

  @Builder
  sessionBar() {
    Row({ space: 8 }) {
      SymbolGlyph($r('sys.symbol.computer')).fontSize(20).fontColor(['#C3BCB4'])
      Column({ space: 1 }) {
        Text(this.workspace.devices?.find((d): boolean => d.deviceId === this.workspace.selectedDevice)?.name || 'Remote desktop')
          .fontSize(16).fontWeight(FontWeight.Medium).fontColor(Color.White).maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis })
        if (this.workspace.status) {
          Text(this.workspace.status).fontSize(12).fontColor('#CEC8C2')
        }
      }.layoutWeight(1).alignItems(HorizontalAlign.Start)
      if (this.workspace.keyboard && !this.workspace.takeover) {
        this.iconButton(this.editing ? 'Close keyboard' : 'Keyboard', $r('sys.symbol.keyboard'),
          this.editing ? '#221D1B' : Color.White, this.editing ? '#EAC5B4' : '#363330', (): void => {
            this.editing = !this.editing;
            if (!this.editing) this.text = '';
          })
      }
      this.iconButton('Disconnect', $r('sys.symbol.power'), '#FFC1B9', '#40302E', (): void => this.disconnect())
    }.width('100%').padding({ left: 16, right: 8, top: 4, bottom: 4 }).backgroundColor('#252321')
  }

  @Builder
  keyboardDock() {
    Row({ space: 4 }) {
      TextInput({ text: this.text, placeholder: 'Text to type' }).layoutWeight(1).height(44)
        .backgroundColor('#363330').fontColor(Color.White).placeholderColor('#C3BCB4').borderRadius(10)
        .enterKeyType(EnterKeyType.Send)
        .onChange((s: string): void => { this.text = s; }).onSubmit((): void => this.sendText())
      Button({ type: ButtonType.Normal }) {
        SymbolGlyph($r('sys.symbol.arrow_up')).fontSize(20).fontColor(['#221D1B'])
      }.width(44).height(44).padding(0).borderRadius(10).backgroundColor('#EAC5B4')
        .accessibilityText('Send').enabled(this.canSend()).onClick((): void => this.sendText())
      this.iconButton('Backspace', $r('sys.symbol.delete_left'), Color.White, '#363330',
        (): void => this.sendKey(pb.v1.DesktopKeyboard.Key.BACKSPACE))
      this.iconButton('Return', $r('sys.symbol.return_down_left'), Color.White, '#363330',
        (): void => this.sendKey(pb.v1.DesktopKeyboard.Key.RETURN))
    }.width('100%').padding(6).backgroundColor('#252321')
  }

  build() {
    Column() {
      if (this.workspace.sessionOpen) {
        this.sessionBar()
        if (this.workspace.takeover) {
          Column({ space: 12 }) {
            Text((this.workspace.takeover.controller ?? '') + ' is using this desktop.').fontSize(18)
            Button('Keep current session').onClick((): void => this.disconnect())
            Button('Disconnect and connect').onClick((): void => this.core.send({ desktopSession: {
              device: this.workspace.selectedDevice, confirmTakeover: this.workspace.takeover?.confirmation } }))
          }.padding(20)
        } else {
          ForEach([this.sessionId], (_: string): void => {
            RemoteSurface({ core: this.core, workspace: this.workspace })
          }, (id: string): string => id)
          if (this.workspace.keyboard && this.editing) { this.keyboardDock() }
        }
      } else {
        this.launcher()
      }
    }.width('100%').height('100%').bindSheet($$this.settingsOpen, this.settings())
  }
}

@ComponentV2
struct RemoteSettings {
  @Param @Require settings: pb.v1.IDesktopStreamSettings;
  @Event save: (s: pb.v1.IDesktopStreamSettings) => void = () => {};
  @Event close: () => void = () => {};
  @Local edge: number = 0;
  @Local fps: number = 0;
  @Local rate: number = 0;
  @Local quality: number = 0;
  @Local cursor: boolean = false;

  aboutToAppear(): void {
    this.edge = this.settings.longEdge ?? 0; this.fps = this.settings.fps ?? 0;
    this.rate = this.settings.bitrateKbps ?? 0; this.quality = this.settings.jpegQuality ?? 0;
    this.cursor = this.settings.showCursor ?? false;
  }
  @Builder
  choice(label: string, values: number[], value: number, change: (value: number) => void) {
    Row() {
      Text(label).layoutWeight(1)
      Select(values.map((v: number): SelectOption => ({ value: v === 0 ? 'Unlimited' : v.toString() })))
        .value(value === 0 ? 'Unlimited' : value.toString()).onSelect((i: number): void => change(values[i]))
    }
  }
  build() {
    Scroll() {
      Column({ space: 12 }) {
        Text('Stream settings').fontSize(24).fontWeight(FontWeight.Bold).padding({ bottom: 8 })
        this.choice('Longest edge (px)', [640, 1280, 1920, 2560], this.edge, (n: number): void => { this.edge = n; })
        this.choice('Frame rate (fps)', [5, 10, 15, 30, 60], this.fps, (n: number): void => { this.fps = n; })
        this.choice('Bitrate (kbps)', [0, 1000, 3000, 5000, 10000, 20000, 50000], this.rate, (n: number): void => { this.rate = n; })
        this.choice('Quality (%)', [45, 65, 85], this.quality, (n: number): void => { this.quality = n; })
        Row() {
          Text('Show host cursor').layoutWeight(1)
          Toggle({ type: ToggleType.Switch, isOn: this.cursor }).onChange((on: boolean): void => { this.cursor = on; })
        }
        Row({ space: 12 }) {
          Button('Cancel').backgroundColor($r('app.color.composer')).fontColor($r('sys.color.font_primary')).onClick((): void => this.close())
          Button('Save').backgroundColor($r('sys.color.font_primary')).fontColor($r('sys.color.font_on_primary')).onClick((): void => this.save({ longEdge: this.edge, fps: this.fps, bitrateKbps: this.rate,
            jpegQuality: this.quality, showCursor: this.cursor }))
        }
      }.alignItems(HorizontalAlign.Start).padding(24).width('100%').constraintSize({ maxWidth: 560 })
    }
  }
}
