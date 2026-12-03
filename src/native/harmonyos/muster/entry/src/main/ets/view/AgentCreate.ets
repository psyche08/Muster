import { MusterCore } from '../core/MusterCore';
import { muster as pb } from '../proto/muster';

@ComponentV2
export struct AgentCreate {
  @Param @Require core: MusterCore;
  @Param @Require agents: pb.app.IAgentsView;
  @Param desktop: boolean = false;
  @Event close: () => void = () => {};
  @Local device: string = '';
  @Local provider: string = '';
  @Local directory: string = '';
  @Local message: string = '';
  @Local model: string = '';

  private hosts(): pb.v1.IMemberView[] {
    return (this.desktop ? this.agents.nativeCreateHosts : this.agents.createHosts) ?? [];
  }
  private providers(): string[] {
    return (this.desktop ? this.agents.nativeCreateApps : this.agents.createAgents) ?? [];
  }
  private label(value: string): string {
    return this.desktop ? value : this.agents.createAgentLabels?.[value] ?? value;
  }
  aboutToAppear(): void {
    const draft = this.desktop ? this.agents.nativeCreateDraft : null;
    this.device = this.hosts().find((h): boolean => h.deviceId === draft?.deviceId)?.deviceId ?? this.hosts()[0]?.deviceId ?? '';
    this.provider = this.providers().find((p): boolean => p === draft?.provider) ?? this.providers()[0] ?? '';
    this.directory = draft?.directory ?? '';
    this.message = draft?.prompt ?? '';
  }
  private submit(): void {
    if (this.desktop) {
      this.core.send({ nativeCreate: { deviceId: this.device, provider: this.provider, directory: this.directory, prompt: this.message } });
    } else {
      this.core.send({ orcaCreate: { deviceId: this.device, agent: this.provider, directory: this.directory, catbossModel: this.model } });
    }
    this.close();
  }
  @Builder
  fieldLabel(label: string) {
    Text(label).fontSize(14).fontWeight(FontWeight.Medium)
  }

  build() {
    Scroll() {
      Column({ space: 18 }) {
        Text(this.desktop ? 'New desktop session' : 'New CLI session').fontSize(25).fontWeight(FontWeight.Bold)
        Column({ space: 8 }) {
          this.fieldLabel('Device')
          Select(this.hosts().map((h): SelectOption => ({ value: h.name || h.deviceId || '' })))
            .value(this.hosts().find((h): boolean => h.deviceId === this.device)?.name ?? 'Select device')
            .width('100%').height(44).borderRadius(10).accessibilityDescription('Device')
            .onSelect((i: number): void => { this.device = this.hosts()[i]?.deviceId ?? ''; })
        }.width('100%').alignItems(HorizontalAlign.Start)
        Column({ space: 8 }) {
          this.fieldLabel(this.desktop ? 'Desktop app' : 'CLI agent')
          Select(this.providers().map((p): SelectOption => ({ value: this.label(p) })))
            .value(this.label(this.provider)).width('100%').height(44).borderRadius(10)
            .accessibilityDescription(this.desktop ? 'Desktop app' : 'CLI agent')
            .onSelect((i: number): void => { this.provider = this.providers()[i] ?? ''; })
        }.width('100%').alignItems(HorizontalAlign.Start)
        Column({ space: 8 }) {
          this.fieldLabel('Working directory')
          TextInput({ text: this.directory, placeholder: 'Absolute path on this device' }).height(44).borderRadius(10)
            .onChange((s: string): void => { this.directory = s; })
        }.width('100%').alignItems(HorizontalAlign.Start)
        Column({ space: 8 }) {
          if (this.desktop) {
            this.fieldLabel('First message')
            TextArea({ text: this.message, placeholder: 'Message to start the session' })
              .constraintSize({ minHeight: 72 }).borderRadius(10).onChange((s: string): void => { this.message = s; })
          } else {
            this.fieldLabel('CatBoss model ID (optional)')
            TextInput({ text: this.model, placeholder: 'Use the default account' }).height(44).borderRadius(10)
              .onChange((s: string): void => { this.model = s; })
          }
        }.width('100%').alignItems(HorizontalAlign.Start)
        Row({ space: 12 }) {
          Button('Cancel').height(44).buttonStyle(ButtonStyleMode.TEXTUAL).fontColor($r('sys.color.font_secondary'))
            .onClick((): void => this.close())
          Button('Create').height(44).borderRadius(10).backgroundColor($r('sys.color.font_primary'))
            .fontColor($r('sys.color.font_on_primary')).enabled(this.hosts().some((h): boolean => h.deviceId === this.device) &&
              this.providers().includes(this.provider) && !(this.desktop ? this.agents.nativeCreating : this.agents.creating) &&
              (!this.desktop || (this.directory.trim().startsWith('/') && this.message.trim().length > 0)))
            .onClick((): void => this.submit())
        }.width('100%').justifyContent(FlexAlign.End)
      }.alignItems(HorizontalAlign.Start).padding(24).width('100%').constraintSize({ maxWidth: 560 })
    }
  }
}
