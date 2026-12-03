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
  build() {
    Scroll() {
      Column({ space: 12 }) {
        Text(this.desktop ? 'New desktop session' : 'New CLI session').fontSize(20)
        Select(this.hosts().map((h): SelectOption => ({ value: h.name || h.deviceId || '' })))
          .value(this.hosts().find((h): boolean => h.deviceId === this.device)?.name ?? 'Select device')
          .onSelect((i: number): void => { this.device = this.hosts()[i]?.deviceId ?? ''; })
        Select(this.providers().map((p): SelectOption => ({ value: this.label(p) })))
          .value(this.label(this.provider)).onSelect((i: number): void => { this.provider = this.providers()[i] ?? ''; })
        TextInput({ text: this.directory, placeholder: 'Absolute directory on the selected device' })
          .onChange((s: string): void => { this.directory = s; })
        if (this.desktop) {
          TextArea({ text: this.message, placeholder: 'First message' }).onChange((s: string): void => { this.message = s; })
        } else {
          TextInput({ text: this.model, placeholder: 'CatBoss model ID (optional)' }).onChange((s: string): void => { this.model = s; })
        }
        Row({ space: 12 }) {
          Button('Cancel').onClick((): void => this.close())
          Button('Create').enabled(this.hosts().some((h): boolean => h.deviceId === this.device) &&
            this.providers().includes(this.provider) && !(this.desktop ? this.agents.nativeCreating : this.agents.creating) &&
            (!this.desktop || (this.directory.trim().startsWith('/') && this.message.trim().length > 0)))
            .onClick((): void => this.submit())
        }
      }.padding(16).width('100%')
    }
  }
}
