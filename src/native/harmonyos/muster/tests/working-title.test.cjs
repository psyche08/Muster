// Run with Node and the TypeScript compiler bundled with DevEco Studio.
// Tests the running turn's clock and Rust's token label beside a Working
// title (entry/src/main/ets/view/WorkingTitle.ts, ADR 0411).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require(process.env.TYPESCRIPT_PATH || '/Applications/DevEco-Studio.app/Contents/tools/ohpm/node_modules/typescript');
const file = path.join(__dirname, '../entry/src/main/ets/view/WorkingTitle.ts');
const code = ts.transpileModule(fs.readFileSync(file, 'utf8'),
  { compilerOptions: { target: ts.ScriptTarget.ES2020, module: ts.ModuleKind.CommonJS } }).outputText;
const title = {};
vm.runInNewContext(code, { exports: title });
let count = 0;
function test(name, run) { run(); count++; console.log(`ok ${count} - ${name}`); }

test('elapsed time is a stopwatch and never negative', () => {
  assert.deepEqual([-3, 0, 45, 72, 3599, 3600, 7510, 36000].map(title.elapsedLabel),
    ['0:00', '0:00', '0:45', '1:12', '59:59', '1:00:00', '2:05:10', '10:00:00']);
});
test('the title leaves out what Rust does not know', () => {
  const now = 1700000072;
  assert.equal(title.workingTitle('Working', 0, '', now), 'Working');
  assert.equal(title.workingTitle('Working', 1700000000, '', now), 'Working · 1:12');
  assert.equal(title.workingTitle('Working', 1700000000, '3.4k tokens', now), 'Working · 3.4k tokens · 1:12');
  assert.equal(title.workingTitle('Working', 0, '3.4k tokens', now), 'Working · 3.4k tokens');
});
console.log(`1..${count}`);
