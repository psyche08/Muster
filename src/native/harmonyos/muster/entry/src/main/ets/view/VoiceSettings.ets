// The owner's own speech-to-text service for the composer's microphone
// (ADR 0010, ADR 0020), as on the Apple shells: presets fill the fields, the
// key field is write-only, and Shared Rust validates, stores and tests
// (`ViewModel.voice_input`, `Intent.voice_input`). Recording itself is not
// on this shell yet; the composer's mic opens these settings while
// `ComposerVoiceView.setup` holds.
import { MusterCore } from '../core/MusterCore';
import { MusterTextInput } from '../input/KeyboardFields';
import { muster as pb } from '../proto/muster';

@ComponentV2
export struct VoiceInputSettings {
  @Param @Require core: MusterCore;
  @Param @Require status: pb.v1.IVoiceInputStatus;
  @Local preset: string = 'custom';
  @Local format: string = 'openai';
  @Local baseUrl: string = '';
  @Local model: string = '';
  @Local language: string = '';
  @Local apiKey: string = '';
  // Not `enabled`: CustomComponent already has an enabled() attribute (SDK 26).
  @Local voiceOn: boolean = true;
  private loaded: boolean = false;

  aboutToAppear(): void { this.load(); }

  @Monitor('status')
  statusChanged(): void { this.load(); }

  private presets(): pb.v1.IVoiceInputPreset[] { return this.status.presets ?? []; }
  private current(): pb.v1.IVoiceInputPreset | undefined {
    return this.presets().find((p: pb.v1.IVoiceInputPreset): boolean => p.id === this.preset);
  }
  private urlPrompt(): string { return this.current()?.baseUrl || 'https://example.com/v1'; } // i18n: example URL
  private busy(): boolean { return this.status.busy === true; }

  /** Rust sends the stored key only to the address it was saved for. */
  private keepsKey(): boolean {
    return this.status.keyStored === true &&
      this.baseUrl.trim().replace(new RegExp('/+$'), '') === (this.status.keyBaseUrl ?? '');
  }

  /** A preset fills the fields; Custom keeps what is typed. A key typed for one service never goes to another. */
  private choose(id: string): void {
    this.preset = id;
    const chosen = this.presets().find((p: pb.v1.IVoiceInputPreset): boolean => p.id === id);
    if (chosen === undefined) return;
    this.format = chosen.apiFormat || 'openai';
    const url = chosen.baseUrl ?? '';
    if (url !== '' && url !== this.baseUrl.trim()) {
      this.apiKey = '';
      this.baseUrl = url;
    }
    if (id !== 'custom') this.model = chosen.model ?? '';
    if (this.format !== 'openai') this.language = '';
  }

  /** The saved settings once, or the first preset (the default) when nothing is saved. */
  private load(): void {
    if (this.loaded || this.presets().length === 0) return;
    this.loaded = true;
    if (this.status.keyStored !== true && (this.status.baseUrl ?? '') === '') {
      this.choose(this.presets()[0].id ?? 'custom');
      return;
    }
    this.format = this.status.apiFormat || 'openai';
    this.baseUrl = this.status.baseUrl ?? '';
    this.model = this.status.model ?? '';
    this.language = this.status.language ?? '';
    this.voiceOn = this.status.enabled === true;
    this.preset = this.presets().find((p: pb.v1.IVoiceInputPreset): boolean =>
      p.id !== 'custom' && p.apiFormat === this.format && p.baseUrl === this.baseUrl)?.id ?? 'custom';
  }

  private save(): void {
    const key = this.apiKey;
    this.apiKey = '';
    this.loaded = true;
    this.core.send({ voiceInput: {
      action: pb.v1.VoiceInputRequest.Action.SAVE, enabled: this.voiceOn, apiFormat: this.format,
      baseUrl: this.baseUrl.trim(), model: this.model.trim(), language: this.language.trim(), apiKey: key } });
  }

  @Builder
  fieldLabel(label: ResourceStr) {
    Text(label).fontSize(14).fontWeight(FontWeight.Medium)
  }

  build() {
    Column({ space: 14 }) {
      if (this.status.supported !== true) {
        if ((this.status.message ?? '') !== '') {
          Text(this.status.message ?? '').fontSize(14).fontColor($r('sys.color.font_secondary'))
            .copyOption(CopyOptions.LocalDevice)
        }
      } else {
        Column({ space: 8 }) {
          this.fieldLabel($r('app.string.voice_service'))
          Select(this.presets().map((p: pb.v1.IVoiceInputPreset): SelectOption => ({ value: p.label || p.id || '' })))
            .selected(Math.max(0, this.presets().findIndex((p: pb.v1.IVoiceInputPreset): boolean => p.id === this.preset)))
            .value(this.current()?.label || this.preset)
            .width('100%').height(44).borderRadius(10).accessibilityDescription($r('app.string.voice_service'))
            .onSelect((index: number): void => { this.choose(this.presets()[index]?.id ?? 'custom'); })
        }.width('100%').alignItems(HorizontalAlign.Start)
        Column({ space: 8 }) {
          this.fieldLabel($r('app.string.voice_api_url'))
          MusterTextInput({ text: this.baseUrl, placeholder: this.urlPrompt(), monospace: true,
            onChange: (value: string): void => { this.baseUrl = value; } })
        }.width('100%').alignItems(HorizontalAlign.Start)
        if (this.format === 'openai') {
          Column({ space: 8 }) {
            this.fieldLabel($r('app.string.chat_options_model'))
            MusterTextInput({ text: this.model, placeholder: $r('app.string.voice_model_placeholder'),
              onChange: (value: string): void => { this.model = value; } })
          }.width('100%').alignItems(HorizontalAlign.Start)
          Column({ space: 8 }) {
            this.fieldLabel($r('app.string.voice_language'))
            MusterTextInput({ text: this.language, placeholder: $r('app.string.voice_language_placeholder'),
              onChange: (value: string): void => { this.language = value; } })
          }.width('100%').alignItems(HorizontalAlign.Start)
        }
        Column({ space: 8 }) {
          this.fieldLabel('API Key') // i18n: product term, the same in both
          // Write-only, and never offered to the password vault.
          TextInput({ text: this.apiKey,
            placeholder: this.keepsKey() ? $r('app.string.voice_key_saved') : $r('app.string.voice_key_required') })
            .type(InputType.Password).enableAutoFill(false).width('100%').height(44).borderRadius(10)
            .onChange((value: string): void => { this.apiKey = value; })
        }.width('100%').alignItems(HorizontalAlign.Start)
        Row() {
          Text($r('app.string.voice_show_mic')).fontSize(14).layoutWeight(1)
          Toggle({ type: ToggleType.Switch, isOn: this.voiceOn })
            .onChange((on: boolean): void => { this.voiceOn = on; })
        }.width('100%')
        Flex({ wrap: FlexWrap.Wrap, alignItems: ItemAlign.Center }) {
          Button($r('app.string.common_save')).height(40).borderRadius(10).margin({ right: 8, bottom: 8 })
            .backgroundColor($r('sys.color.font_primary')).fontColor($r('sys.color.font_on_primary'))
            .enabled(!this.busy()).onClick((): void => this.save())
          Button($r('app.string.voice_test_connection')).height(40).borderRadius(10).margin({ right: 8, bottom: 8 })
            .backgroundColor($r('sys.color.comp_background_tertiary')).fontColor($r('sys.color.font_primary'))
            .enabled(!this.busy() && this.status.keyStored === true && (this.status.baseUrl ?? '') !== '')
            .onClick((): void => {
              this.core.send({ voiceInput: { action: pb.v1.VoiceInputRequest.Action.TEST } });
            })
          if (this.status.keyStored) {
            Button($r('app.string.voice_delete_key')).height(40).borderRadius(10).margin({ right: 8, bottom: 8 })
              .backgroundColor($r('sys.color.comp_background_tertiary')).fontColor('#C62828')
              .enabled(!this.busy())
              .onClick((): void => {
                this.apiKey = '';
                this.voiceOn = false;
                this.core.send({ voiceInput: { action: pb.v1.VoiceInputRequest.Action.CLEAR_KEY } });
              })
          }
          if (this.busy()) { LoadingProgress().width(24).height(24).margin({ bottom: 8 }) }
        }.width('100%')
        if ((this.status.message ?? '') !== '') {
          Text(this.status.message ?? '').fontSize(13).fontColor($r('sys.color.font_secondary'))
            .copyOption(CopyOptions.LocalDevice)
        }
        if ((this.current()?.hint ?? '') !== '') {
          Text(this.current()?.hint ?? '').fontSize(12).fontColor($r('sys.color.font_secondary'))
        }
      }
    }
    .alignItems(HorizontalAlign.Start).width('100%')
  }
}

/**
 * The composer's mic before voice input is set up (ADR 0020): the settings
 * in a sheet, read fresh when it opens. The composer closes it once Rust
 * reports the microphone available.
 */
@ComponentV2
export struct VoiceSetupSheet {
  @Param @Require core: MusterCore;
  @Param @Require status: pb.v1.IVoiceInputStatus;

  aboutToAppear(): void {
    this.core.send({ voiceInput: { action: pb.v1.VoiceInputRequest.Action.GET } });
  }

  build() {
    Scroll() {
      Column() {
        VoiceInputSettings({ core: this.core, status: this.status })
      }
      .padding(24).width('100%').constraintSize({ maxWidth: 560 })
    }
    .width('100%').height('100%').align(Alignment.Top)
  }
}
