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
  build() {
    Column({ space: 8 }) {
      Select((this.workspace.devices ?? []).map((d): SelectOption => ({ value: (d.name ?? '') + (d.connected ? '' : ' · offline') })))
        .value(this.workspace.devices?.find((d): boolean => d.deviceId === this.workspace.selectedDevice)?.name ??
          (this.workspace.devices?.length ? 'Select a desktop' : 'No paired desktops'))
        .enabled(!this.workspace.sessionOpen && !!this.workspace.devices?.length)
        .onSelect((i: number): void => this.core.send({ openRemote: { deviceId: this.workspace.devices?.[i]?.deviceId } }))
      Row({ space: 8 }) {
        if (this.workspace.sessionOpen) {
          Button('Disconnect').onClick((): void => this.disconnect())
        } else {
          Button('Stream settings').onClick((): void => { this.settingsOpen = true; })
          Button('Connect').enabled(this.workspace.canConnect === true)
            .onClick((): void => this.core.send({ desktopSession: { device: this.workspace.selectedDevice, viewNative: 1 } }))
        }
        if (this.workspace.keyboard && !this.editing) {
          Button('Keyboard').onClick((): void => { this.editing = true; })
        }
      }
      if (this.workspace.status) { Text(this.workspace.status).fontSize(14) }
      if (this.workspace.takeover) {
        Text(`${this.workspace.takeover.controller ?? ''} is using this desktop.`)
        Button('Keep current session').onClick((): void => this.disconnect())
        Button('Disconnect and connect').onClick((): void => this.core.send({ desktopSession: {
          device: this.workspace.selectedDevice, confirmTakeover: this.workspace.takeover?.confirmation } }))
      }
      if (this.workspace.keyboard && this.editing) {
        Row() {
          TextInput({ text: this.text, placeholder: 'Text to type' }).layoutWeight(1)
            .onChange((s: string): void => { this.text = s; }).onSubmit((): void => this.sendText())
          Button('Send').enabled(this.canSend()).onClick((): void => this.sendText())
        }
        Row({ space: 6 }) {
          Button('Backspace').onClick((): void => this.sendKey(pb.v1.DesktopKeyboard.Key.BACKSPACE))
          Button('Return').onClick((): void => this.sendKey(pb.v1.DesktopKeyboard.Key.RETURN))
          Button('Done').onClick((): void => { this.editing = false; this.text = ''; })
        }
      }
      if (this.workspace.sessionOpen && !this.workspace.takeover) {
        ForEach([this.workspace.nativeSession?.toString() ?? ''], (_: string): void => {
          RemoteSurface({ core: this.core, workspace: this.workspace })
        }, (id: string): string => id)
      }
    }.width('100%').height('100%').padding(10).bindSheet($$this.settingsOpen, this.settings())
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
        Text('Stream settings').fontSize(20)
        this.choice('Longest edge (px)', [640, 1280, 1920, 2560], this.edge, (n: number): void => { this.edge = n; })
        this.choice('Frame rate (fps)', [5, 10, 15, 30, 60], this.fps, (n: number): void => { this.fps = n; })
        this.choice('Bitrate (kbps)', [0, 1000, 3000, 5000, 10000, 20000, 50000], this.rate, (n: number): void => { this.rate = n; })
        this.choice('Quality (%)', [45, 65, 85], this.quality, (n: number): void => { this.quality = n; })
        Row() {
          Text('Show host cursor').layoutWeight(1)
          Toggle({ type: ToggleType.Switch, isOn: this.cursor }).onChange((on: boolean): void => { this.cursor = on; })
        }
        Row({ space: 12 }) {
          Button('Cancel').onClick((): void => this.close())
          Button('Save').onClick((): void => this.save({ longEdge: this.edge, fps: this.fps, bitrateKbps: this.rate,
            jpegQuality: this.quality, showCursor: this.cursor }))
        }
      }.padding(16).width('100%')
    }
  }
}
