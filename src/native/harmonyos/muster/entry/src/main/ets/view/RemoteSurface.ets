import Long from 'long';
import { MusterCore } from '../core/MusterCore';
import { muster as pb } from '../proto/muster';

@ComponentV2
export struct RemoteSurface {
  @Param @Require core: MusterCore;
  @Param @Require workspace: pb.app.IRemoteWorkspaceView;
  private controller: XComponentController = new XComponentController();
  private timer: number = -1;
  private session: string = '';
  private device: string = '';
  @Local frameWidth: number = 0;
  @Local frameHeight: number = 0;
  @Local viewWidth: number = 0;
  @Local viewHeight: number = 0;
  @Local offsetX: number = 0;
  @Local offsetY: number = 0;
  private startX: number = 0;
  private startY: number = 0;
  private lastScroll: number = 0;
  private lastMove: number = 0;
  private dragging: boolean = false;
  private lastX: number = 0;
  private lastY: number = 0;

  aboutToAppear(): void {
    this.session = this.workspace.nativeSession?.toString() ?? '0';
    this.device = this.workspace.selectedDevice ?? '';
    this.timer = setInterval((): void => {
      const size = this.core.videoExtent(this.session);
      if (size.length === 2) { this.frameWidth = size[0]; this.frameHeight = size[1]; }
    }, 200);
  }
  aboutToDisappear(): void {
    clearInterval(this.timer);
    this.endDrag();
    this.core.videoSurface(this.session, '');
  }
  private origin(view: number, image: number, offset: number): number {
    return image <= view ? (view - image) / 2 : -Math.max(0, Math.min(offset, image - view));
  }
  private pointer(kind: pb.v1.DesktopPointer.Kind, x: number, y: number, scroll: number = 0): void {
    this.core.send({ desktopSession: { device: this.device, pointer: {
      session: Long.fromString(this.session, true), kind: kind, x: x, y: y, scroll: scroll } } });
  }
  private touch(kind: pb.v1.DesktopPointer.Kind, event: GestureEvent, scroll: number = 0): void {
    if (!this.workspace.mouse || this.frameWidth < 2 || this.frameHeight < 2 || !event.fingerList.length) return;
    const finger = event.fingerList[0];
    const x = Math.floor(Math.min(1, Math.max(0, finger.localX / (this.frameWidth - 1))) * 65535);
    const y = Math.floor(Math.min(1, Math.max(0, finger.localY / (this.frameHeight - 1))) * 65535);
    if (kind === pb.v1.DesktopPointer.Kind.DRAG_START) this.dragging = true;
    if (kind === pb.v1.DesktopPointer.Kind.DRAG_MOVE) {
      if (!this.dragging || Date.now() - this.lastMove < 50) return;
      this.lastMove = Date.now();
    }
    this.lastX = x;
    this.lastY = y;
    this.pointer(kind, x, y, scroll);
  }
  private endDrag(): void {
    if (this.dragging) this.pointer(pb.v1.DesktopPointer.Kind.DRAG_END, this.lastX, this.lastY);
    this.dragging = false;
  }
  build() {
    Stack({ alignContent: Alignment.TopStart }) {
      Stack() {
        XComponent({ id: 'remote-surface', type: XComponentType.SURFACE, controller: this.controller })
          .onLoad((): void => this.core.videoSurface(this.session, this.controller.getXComponentSurfaceId()))
          .width('100%').height('100%').hitTestBehavior(HitTestMode.None)
        Column().width('100%').height('100%')
          .gesture(GestureGroup(GestureMode.Exclusive,
            PanGesture({ fingers: 3 })
              .onActionStart((): void => {
                this.startX = Math.max(0, -this.origin(this.viewWidth, this.frameWidth, this.offsetX));
                this.startY = Math.max(0, -this.origin(this.viewHeight, this.frameHeight, this.offsetY));
              }).onActionUpdate((e: GestureEvent): void => {
                this.offsetX = this.startX - e.offsetX;
                this.offsetY = this.startY - e.offsetY;
              }),
            PanGesture({ fingers: 2 }).onActionStart((): void => { this.lastScroll = 0; })
              .onActionUpdate((e: GestureEvent): void => {
                const delta = e.offsetY - this.lastScroll;
                if (Math.abs(delta) >= 12) {
                  this.touch(pb.v1.DesktopPointer.Kind.SCROLL, e, delta > 0 ? 1 : -1);
                  this.lastScroll = e.offsetY;
                }
              }),
            TapGesture({ fingers: 2 }).onAction((e: GestureEvent): void => this.touch(pb.v1.DesktopPointer.Kind.SECONDARY, e)),
            PanGesture({ fingers: 1 })
              .onActionStart((e: GestureEvent): void => this.touch(pb.v1.DesktopPointer.Kind.DRAG_START, e))
              .onActionUpdate((e: GestureEvent): void => this.touch(pb.v1.DesktopPointer.Kind.DRAG_MOVE, e))
              .onActionEnd((): void => this.endDrag()).onActionCancel((): void => this.endDrag()),
            TapGesture().onAction((e: GestureEvent): void => this.touch(pb.v1.DesktopPointer.Kind.PRIMARY, e))))
      }.width(Math.max(1, this.frameWidth)).height(Math.max(1, this.frameHeight))
        .position({ x: this.origin(this.viewWidth, this.frameWidth, this.offsetX), y: this.origin(this.viewHeight, this.frameHeight, this.offsetY) })
      if (this.frameWidth <= 0) {
        Text(this.frameWidth < 0 ? $r('app.string.remote_decoder_failed') : $r('app.string.remote_waiting_video'))
          .fontColor(Color.White).padding(12)
      }
    }.width('100%').layoutWeight(1).clip(true).backgroundColor(Color.Black)
      .onAreaChange((_: Area, area: Area): void => {
        this.viewWidth = Number(area.width); this.viewHeight = Number(area.height);
      })
  }
}
