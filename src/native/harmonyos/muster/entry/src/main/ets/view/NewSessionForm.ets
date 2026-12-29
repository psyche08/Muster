// The one way to start an agent session (ADR 0020): a device, any provider
// it offers (a native CLI or a desktop app), a folder typed, picked from
// recent folders, projects and environments, or browsed on that device, and
// an optional model. Rust owns every choice (`AgentsView.new_session`) and
// answers each one with a new view model; this form keeps only the text
// being typed.
import { MusterCore } from '../core/MusterCore';
import { str } from '../core/Strings';
import { MusterTextArea, MusterTextInput } from '../input/KeyboardFields';
import { muster as pb } from '../proto/muster';
import { ErrorLine } from './Workspace';

/** The last folder of a path, "/" and "\" alike. */
function folderName(path: string): string {
  const parts = path.split(new RegExp('[/\\\\]')).filter((part: string): boolean => part !== '');
  return parts.length > 0 ? parts[parts.length - 1] : path;
}

@ComponentV2
export struct NewSessionForm {
  @Param @Require core: MusterCore;
  @Param @Require agents: pb.app.IAgentsView;
  @Event close: () => void = (): void => {};
  @Local directory: string = '';
  @Local model: string = '';
  @Local prompt: string = '';
  @Local gateway: string = '';
  /** The folder browser instead of the form. */
  @Local browsing: boolean = false;

  private form(): pb.app.INewSessionView { return this.agents.newSession ?? pb.app.NewSessionView.create(); }
  private devices(): pb.app.INewSessionDevice[] { return this.form().devices ?? []; }
  private device(): pb.app.INewSessionDevice | undefined {
    return this.devices().find((d: pb.app.INewSessionDevice): boolean => d.deviceId === this.form().deviceId);
  }
  private providers(): pb.app.INewSessionProvider[] { return this.device()?.providers ?? []; }
  private provider(): pb.app.INewSessionProvider | undefined {
    return this.providers().find((p: pb.app.INewSessionProvider): boolean => p.id === this.form().provider);
  }
  private isCli(): boolean { return this.provider()?.kind === 'cli'; }
  private deviceName(): string { return this.device()?.name || str($r('app.string.new_session_the_device')); }
  private browser(): pb.app.INewSessionBrowser { return this.form().browser ?? pb.app.NewSessionBrowser.create(); }

  private ready(): boolean {
    const provider = this.provider();
    if (provider === undefined || this.form().creating === true) return false;
    if (this.directory.trim() === '') return false;
    if (provider.needsPrompt === true && this.prompt.trim() === '') return false;
    return this.gateway === '' || (this.form().gateways ?? []).some((g: pb.v1.IGatewayOption): boolean => g.handle === this.gateway);
  }

  // Opening the form starts on the device the Agents screen shows, or on a
  // desktop create that failed and was kept.
  aboutToAppear(): void {
    const draft = this.agents.nativeCreateDraft;
    if (draft) {
      this.directory = draft.directory ?? '';
      this.prompt = draft.prompt ?? '';
      this.model = draft.model ?? '';
      this.core.send({ newSessionSelect: { deviceId: draft.deviceId ?? '', provider: draft.provider ?? '' } });
    } else {
      this.core.send({ newSessionSelect: {} });
    }
  }

  /** The route is CLI-only: it goes off when Rust's provider is not a CLI. */
  @Monitor('agents')
  formChanged(): void { if (this.gateway && !this.isCli()) this.gateway = ''; }

  private browse(path: string): void {
    this.core.send({ newSessionBrowse: { deviceId: this.form().deviceId ?? '', path: path } });
  }

  private openBrowser(): void {
    this.browsing = true;
    if ((this.browser().path ?? '') === '' && this.browser().loading !== true) this.browse('');
  }

  private create(): void {
    this.core.send({ newSessionCreate: {
      deviceId: this.form().deviceId ?? '', provider: this.form().provider ?? '', directory: this.directory.trim(),
      model: this.gateway ? '' : this.model.trim(), prompt: this.prompt, gatewayHandle: this.gateway } });
    this.close();
  }

  private routeTitle(): ResourceStr {
    const current = (this.form().gateways ?? []).find((g: pb.v1.IGatewayOption): boolean => g.handle === this.gateway);
    return current?.name ?? $r('app.string.new_session_use_gateway');
  }

  private routeMenu(): MenuElement[] {
    const items: MenuElement[] = [{ value: $r('app.string.new_session_provider_default'), action: (): void => { this.gateway = ''; } }];
    for (const g of this.form().gateways ?? []) {
      items.push({ value: (g.name ?? '') + (g.external ? ' · HTTPS' : ' · LAN / VNet'), action: (): void => { this.gateway = g.handle ?? ''; } });
    }
    return items;
  }

  private modelMenu(): MenuElement[] {
    const items: MenuElement[] = [{ value: $r('app.string.new_session_provider_default'), action: (): void => { this.model = ''; } }];
    for (const name of this.form().models ?? []) {
      items.push({ value: name, action: (): void => { this.model = name; } });
    }
    return items;
  }

  @Builder
  fieldLabel(label: ResourceStr) {
    Text(label).fontSize(14).fontWeight(FontWeight.Medium)
  }

  @Builder
  footnote(text: ResourceStr) {
    Text(text).fontSize(12).fontColor($r('sys.color.font_secondary'))
  }

  build() {
    Column() {
      if (this.browsing) {
        this.folderBrowser()
      } else {
        this.fields()
      }
    }
    .width('100%').height('100%')
  }

  @Builder
  fields() {
    Scroll() {
      Column({ space: 18 }) {
        Text($r('app.string.agents_new_session')).fontSize(25).fontWeight(FontWeight.Bold)
        Column({ space: 8 }) {
          this.fieldLabel($r('app.string.new_session_device'))
          Select(this.devices().map((d: pb.app.INewSessionDevice): SelectOption =>
            ({ value: d.isSelf ? $r('app.string.new_session_this_device', d.name ?? '') : (d.name || d.deviceId || '') })))
            .selected(Math.max(0, this.devices().findIndex((d: pb.app.INewSessionDevice): boolean => d.deviceId === this.form().deviceId)))
            .value(this.device() === undefined ? $r('app.string.new_session_select_device') :
              (this.device()?.isSelf ? $r('app.string.new_session_this_device', this.device()?.name ?? '') : (this.device()?.name ?? '')))
            .width('100%').height(44).borderRadius(10).accessibilityDescription($r('app.string.new_session_device'))
            .onSelect((index: number): void => {
              if (this.devices()[index]?.deviceId !== this.form().deviceId) {
                this.directory = '';
                this.model = '';
                this.gateway = '';
              }
              this.core.send({ newSessionSelect: { deviceId: this.devices()[index]?.deviceId ?? '' } });
            })
        }.width('100%').alignItems(HorizontalAlign.Start)
        Column({ space: 8 }) {
          this.fieldLabel($r('app.string.new_session_provider'))
          Select(this.providers().map((p: pb.app.INewSessionProvider): SelectOption => ({ value: p.label || p.id || '' })))
            .selected(Math.max(0, this.providers().findIndex((p: pb.app.INewSessionProvider): boolean => p.id === this.form().provider)))
            .value(this.provider()?.label || $r('app.string.new_session_select_provider'))
            .width('100%').height(44).borderRadius(10).accessibilityDescription($r('app.string.new_session_provider'))
            .onSelect((index: number): void => {
              if (this.providers()[index]?.id !== this.form().provider) {
                this.directory = '';
                this.model = '';
                this.gateway = '';
              }
              this.core.send({ newSessionSelect: { deviceId: this.form().deviceId ?? '',
                provider: this.providers()[index]?.id ?? '' } });
            })
        }.width('100%').alignItems(HorizontalAlign.Start)
        Column({ space: 8 }) {
          this.fieldLabel($r('app.string.new_session_folder'))
          MusterTextInput({ text: this.directory, placeholder: $r('app.string.new_session_folder_placeholder', this.deviceName()),
            monospace: true,
            onChange: (value: string): void => { this.directory = value; } })
          if (this.form().canBrowse) {
            Button({ type: ButtonType.Normal }) {
              Text($r('app.string.new_session_browse', this.deviceName())).fontSize(14).fontColor($r('app.color.accent'))
            }
            .height(36).padding({ left: 4, right: 4 }).backgroundColor(Color.Transparent)
            .onClick((): void => { this.openBrowser(); })
          }
        }.width('100%').alignItems(HorizontalAlign.Start)
        if ((this.form().places ?? []).length > 0) {
          Column({ space: 4 }) {
            this.fieldLabel($r('app.string.new_session_places'))
            ForEach(this.form().places ?? [], (place: pb.app.INewSessionPlace): void => {
              this.placeRow(place)
            }, (place: pb.app.INewSessionPlace, index: number): string => `${index}-${place.kind}-${place.path}`)
          }.width('100%').alignItems(HorizontalAlign.Start)
        }
        if (!this.form().fixedTarget) {
          Column({ space: 8 }) {
            this.fieldLabel($r('app.string.chat_options_model'))
            Row({ space: 8 }) {
              Column() {
                MusterTextInput({ text: this.model,
                  placeholder: $r('app.string.new_session_model_placeholder'),
                  onChange: (value: string): void => { this.model = value; } })
              }.layoutWeight(1)
              if ((this.form().models ?? []).length > 0 && !this.gateway) {
                Button({ type: ButtonType.Normal }) {
                  SymbolGlyph($r('sys.symbol.chevron_down')).fontSize(16).fontColor([$r('sys.color.font_primary')])
                }
                .width(44).height(44).padding(0).borderRadius(10).backgroundColor($r('sys.color.comp_background_tertiary'))
                .accessibilityText($r('app.string.new_session_choose_model')).bindMenu(this.modelMenu())
              }
            }.width('100%').enabled(!this.gateway)
            if (this.isCli()) {
              Button(this.routeTitle()).bindMenu(this.routeMenu())
              if (this.form().gatewayError) { Text(this.form().gatewayError ?? '') }
            }
            this.footnote(this.gateway ? $r('app.string.new_session_gateway_note') : $r('app.string.new_session_model_note'))
          }.width('100%').alignItems(HorizontalAlign.Start)
        }
        if (this.provider()?.needsPrompt === true) {
          Column({ space: 8 }) {
            this.fieldLabel($r('app.string.new_session_first_message'))
            MusterTextArea({ text: this.prompt, placeholder: $r('app.string.new_session_first_message_placeholder'), minHeight: 100,
              onChange: (value: string): void => { this.prompt = value; } })
            this.footnote(this.form().requiresUnlocked ? $r('app.string.new_session_unlocked') : $r('app.string.new_session_first_message_note'))
          }.width('100%').alignItems(HorizontalAlign.Start)
        }
        Row({ space: 12 }) {
          Button($r('app.string.common_cancel')).height(44).buttonStyle(ButtonStyleMode.TEXTUAL).fontColor($r('sys.color.font_secondary'))
            .onClick((): void => this.close())
          Button(this.form().creating ? $r('app.string.common_creating') : $r('app.string.common_create')).height(44).borderRadius(10)
            .backgroundColor($r('sys.color.font_primary')).fontColor($r('sys.color.font_on_primary'))
            .enabled(this.ready()).opacity(this.ready() ? 1 : 0.4)
            .onClick((): void => this.create())
        }.width('100%').justifyContent(FlexAlign.End)
      }.alignItems(HorizontalAlign.Start).padding(24).width('100%').constraintSize({ maxWidth: 560 })
    }
    .width('100%').height('100%').align(Alignment.Top)
  }

  /** A recent folder, project or environment; tapping it fills the folder field. */
  @Builder
  placeRow(place: pb.app.INewSessionPlace) {
    Row({ space: 10 }) {
      // Only glyphs this shell already builds with: a missing symbol name fails the build.
      SymbolGlyph(place.kind === 'recent' ? $r('sys.symbol.arrow_clockwise') :
        (place.kind === 'project' ? $r('sys.symbol.doc') : $r('sys.symbol.computer')))
        .fontSize(16).fontColor([$r('sys.color.font_secondary')]).width(20)
      Column({ space: 2 }) {
        Row({ space: 6 }) {
          Text(place.name ?? '').fontSize(15).maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis }).flexShrink(1)
          Text(place.detail ?? '').fontSize(11).fontColor($r('sys.color.font_secondary')).maxLines(1)
        }
        Text(place.path ?? '').fontSize(12).fontFamily('monospace').fontColor($r('sys.color.font_secondary'))
          .maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis }).ellipsisMode(EllipsisMode.CENTER)
      }.alignItems(HorizontalAlign.Start).layoutWeight(1)
      if (this.directory === (place.path ?? '')) {
        SymbolGlyph($r('sys.symbol.checkmark')).fontSize(16).fontColor([$r('app.color.accent')])
      }
    }
    .width('100%').padding({ top: 8, bottom: 8 })
    .accessibilityText(place.name ?? '').accessibilityDescription(place.detail ?? '')
    .accessibilitySelected(this.directory === (place.path ?? ''))
    .onClick((): void => { this.directory = place.path ?? ''; })
  }

  /** One folder on the chosen device at a time; Rust lists it (folder names only) and keeps the listing. */
  @Builder
  folderBrowser() {
    Column() {
      Row({ space: 8 }) {
        Button({ type: ButtonType.Circle }) {
          SymbolGlyph($r('sys.symbol.chevron_left')).fontSize(20).fontColor([$r('sys.color.font_primary')])
        }
        .width(40).height(40).backgroundColor(Color.Transparent).accessibilityText($r('app.string.new_session_back_to_form'))
        .onClick((): void => { this.browsing = false; })
        Text((this.browser().path ?? '') === '' ? $r('app.string.new_session_folders') : folderName(this.browser().path ?? ''))
          .fontSize(20).fontWeight(FontWeight.Bold).maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis })
          .layoutWeight(1)
      }
      .width('100%').padding({ left: 12, right: 16, top: 12, bottom: 4 })
      if ((this.browser().error ?? '') !== '') {
        ErrorLine(this.browser().error ?? '')
      }
      List() {
        if ((this.browser().parent ?? '') !== '') {
          ListItem() {
            Row({ space: 10 }) {
              SymbolGlyph($r('sys.symbol.arrow_up')).fontSize(16).fontColor([$r('app.color.accent')])
              Text($r('app.string.new_session_up_to', folderName(this.browser().parent ?? ''))).fontSize(15).fontColor($r('app.color.accent'))
                .maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis })
            }
            .width('100%').padding({ left: 16, right: 16, top: 12, bottom: 12 })
            .onClick((): void => { this.browse(this.browser().parent ?? ''); })
          }
        }
        ForEach(this.browser().entries ?? [], (entry: pb.v1.IDirectoryEntry): void => {
          ListItem() {
            Row({ space: 10 }) {
              Text(entry.name ?? '').fontSize(15).maxLines(1).textOverflow({ overflow: TextOverflow.Ellipsis }).flexShrink(1)
              if (entry.repository) {
                Text('git').fontSize(11).fontFamily('monospace').padding({ left: 5, right: 5, top: 1, bottom: 1 }) // i18n: product name
                  .borderRadius(8).backgroundColor($r('sys.color.comp_background_tertiary'))
              }
              Blank()
              SymbolGlyph($r('sys.symbol.chevron_right')).fontSize(12).fontColor([$r('sys.color.font_tertiary')])
            }
            .width('100%').padding({ left: 16, right: 16, top: 12, bottom: 12 })
            .onClick((): void => { this.browse(entry.path ?? ''); })
          }
        }, (entry: pb.v1.IDirectoryEntry): string => entry.path ?? entry.name ?? '')
        if (this.browser().truncated) {
          ListItem() {
            Text($r('app.string.new_session_truncated')).fontSize(12)
              .fontColor($r('sys.color.font_secondary')).padding(16)
          }
        }
        if ((this.browser().entries ?? []).length === 0 && this.browser().loading !== true &&
          (this.browser().error ?? '') === '' && (this.browser().path ?? '') !== '') {
          ListItem() {
            Text($r('app.string.new_session_no_subfolders')).fontSize(14).fontColor($r('sys.color.font_secondary')).padding(16)
          }
        }
        if (this.browser().loading === true && (this.browser().entries ?? []).length === 0) {
          ListItem() { LoadingProgress().width(32).height(32).margin(24) }.width('100%')
        }
      }
      .width('100%').layoutWeight(1)
      .divider({ strokeWidth: 0.5, color: $r('sys.color.comp_divider'), startMargin: 16, endMargin: 16 })
      Column({ space: 8 }) {
        Text(this.browser().path ?? '').fontSize(12).fontFamily('monospace').fontColor($r('sys.color.font_secondary'))
          .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis }).ellipsisMode(EllipsisMode.CENTER).width('100%')
        Row({ space: 12 }) {
          if ((this.browser().home ?? '') !== '' && this.browser().home !== this.browser().path) {
            Button({ type: ButtonType.Normal }) {
              Text($r('app.string.new_session_home')).fontSize(14).fontColor($r('sys.color.font_primary'))
            }
            .height(40).padding({ left: 12, right: 12 }).borderRadius(10).backgroundColor($r('sys.color.comp_background_tertiary'))
            .onClick((): void => { this.browse(''); })
          }
          Blank()
          Button($r('app.string.new_session_use_folder')).height(40).borderRadius(10)
            .backgroundColor($r('sys.color.font_primary')).fontColor($r('sys.color.font_on_primary'))
            .enabled((this.browser().path ?? '') !== '' && this.browser().loading !== true)
            .opacity((this.browser().path ?? '') !== '' && this.browser().loading !== true ? 1 : 0.4)
            .onClick((): void => {
              this.directory = this.browser().path ?? '';
              this.browsing = false;
            })
        }.width('100%')
      }
      .width('100%').padding({ left: 16, right: 16, top: 10, bottom: 16 }).backgroundColor($r('sys.color.background_secondary'))
    }
    .width('100%').height('100%')
  }
}
