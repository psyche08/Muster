// The component that draws a timeline block, by the kind Shared Rust gave it
// (ADR 0416). Rust decides every kind, title and default; this only picks the
// view, so each kind the core emits is drawn on purpose. The core's contract
// test lists the kinds (muster-app-core `render/block_kinds.rs`);
// tests/block-presentation.test.cjs mirrors it. A kind from a newer core
// shows as its message.
export enum BlockPresentation {
  Message = 'message',
  Working = 'working',
  Activity = 'activity',
  Reasoning = 'reasoning',
  Diff = 'diff',
  Notice = 'notice',
  Summary = 'summary',
  CompactContext = 'compact_context',
  ProviderCard = 'provider_card',
  AdmittedSend = 'admitted_send',
}

export function blockPresentation(kind: string): BlockPresentation {
  switch (kind) {
    case 'working': return BlockPresentation.Working;
    case 'activity': return BlockPresentation.Activity;
    case 'reasoning': return BlockPresentation.Reasoning;
    case 'diff': return BlockPresentation.Diff;
    case 'notice': return BlockPresentation.Notice;
    case 'summary': return BlockPresentation.Summary;
    case 'compact_context': return BlockPresentation.CompactContext;
    case 'provider_card': return BlockPresentation.ProviderCard;
    case 'admitted_send': return BlockPresentation.AdmittedSend;
    default: return BlockPresentation.Message;
  }
}

/** Inside a Worked group: tool groups, reasoning and notices; anything else shows as its message. */
export function workingChildPresentation(kind: string): BlockPresentation {
  const shown = blockPresentation(kind);
  if (shown === BlockPresentation.Activity || shown === BlockPresentation.Reasoning || shown === BlockPresentation.Notice) {
    return shown;
  }
  return BlockPresentation.Message;
}
