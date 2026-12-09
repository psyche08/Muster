// Run with Node and the TypeScript compiler bundled with DevEco Studio.
// Tests that every timeline block kind the core emits is drawn on purpose
// (entry/src/main/ets/view/BlockPresentation.ts, ADR 0416). The kinds mirror
// muster-app-core's render/block_kinds.rs.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require(process.env.TYPESCRIPT_PATH || '/Applications/DevEco-Studio.app/Contents/tools/ohpm/node_modules/typescript');
const file = path.join(__dirname, '../entry/src/main/ets/view/BlockPresentation.ts');
const code = ts.transpileModule(fs.readFileSync(file, 'utf8'),
  { compilerOptions: { target: ts.ScriptTarget.ES2020, module: ts.ModuleKind.CommonJS } }).outputText;
const shell = {};
vm.runInNewContext(code, { exports: shell });
const { BlockPresentation, blockPresentation, workingChildPresentation } = shell;
let count = 0;
function test(name, run) { run(); count++; console.log(`ok ${count} - ${name}`); }

// The core's CHAT_BLOCK_KINDS and WORKING_CHILD_KINDS.
const KINDS = ['message', 'working', 'activity', 'reasoning', 'diff', 'notice', 'summary', 'compact_context',
  'provider_card', 'admitted_send'];
const CHILD_KINDS = ['message', 'reasoning', 'activity', 'notice'];
// Synthetic blocks as the core sends them.
const block = kind => ({ id: `synthetic-${kind}`, kind, title: 'Synthetic title', message: { text: 'Synthetic body' } });

test('every core kind has its own presentation', () => {
  const shown = KINDS.map(kind => blockPresentation(block(kind).kind));
  assert.equal(new Set(shown).size, KINDS.length, 'one component per kind');
  assert.deepEqual(new Set(shown), new Set(Object.values(BlockPresentation)), 'no component without a kind');
  assert.equal(blockPresentation('message'), BlockPresentation.Message);
});
test('a working group draws reasoning, notices and tools in place', () => {
  assert.deepEqual(CHILD_KINDS.map(kind => workingChildPresentation(block(kind).kind)),
    [BlockPresentation.Message, BlockPresentation.Reasoning, BlockPresentation.Activity, BlockPresentation.Notice]);
});
test('a kind from a newer core shows its message', () => {
  assert.equal(blockPresentation(block('synthetic_future_kind').kind), BlockPresentation.Message);
  assert.equal(blockPresentation(''), BlockPresentation.Message);
  assert.equal(workingChildPresentation('diff'), BlockPresentation.Message);
});
console.log(`1..${count}`);
