// Run with Node and the TypeScript compiler bundled with DevEco Studio.
// Tests how a terminal row is placed by the core's cell widths
// (entry/src/main/ets/view/TerminalRowLayout.ts, ADR 0376).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require(process.env.TYPESCRIPT_PATH || '/Applications/DevEco-Studio.app/Contents/tools/ohpm/node_modules/typescript');
const file = path.join(__dirname, '../entry/src/main/ets/view/TerminalRowLayout.ts');
const code = ts.transpileModule(fs.readFileSync(file, 'utf8'),
  { compilerOptions: { target: ts.ScriptTarget.ES2020, module: ts.ModuleKind.CommonJS } }).outputText;
const row = {};
vm.runInNewContext(code, { exports: row });
// JSON round trip: objects made in the vm context have that realm's prototypes.
const plain = value => JSON.parse(JSON.stringify(value));
const layout = (text, widths = []) => new row.TerminalRowLayout(text, new Uint8Array(widths));
const columns = r => Array.from({ length: r.count }, (_, i) => r.column(i));
const piece = (first, last, from, to, column, cells) => ({ first, last, from, to, column, cells });
const none = () => -1;
let count = 0;
function test(name, run) { run(); count++; console.log(`ok ${count} - ${name}`); }

test('wide characters take two cells and marks share their base', () => {
  const r = layout('中áb', [2, 1, 0, 1]);
  assert.equal(r.count, 4);
  assert.deepEqual(columns(r), [0, 2, 2, 3]);
  assert.equal(r.cells, 4);
  assert.equal(r.column(6), 6, 'past the text each character is one blank cell');
  assert.equal(r.width(0), 2);
  assert.equal(r.width(2), 1);
});
test('rows without widths take one cell per character', () => {
  assert.deepEqual(columns(layout('中a')), [0, 1]);
  assert.deepEqual(columns(new row.TerminalRowLayout('中a', null)), [0, 1]);
  assert.equal(layout('a✓').cells, 2);
  assert.deepEqual(columns(layout('中ab', [2])), [0, 2, 3]);
});
test('a character outside the Basic Multilingual Plane is one character of two UTF-16 units', () => {
  const r = layout('a🙂b', [1, 2, 1]);
  assert.equal(r.count, 3);
  assert.deepEqual(columns(r), [0, 1, 3]);
  assert.deepEqual([0, 1, 2, 3].map(i => r.offset(i)), [0, 1, 3, 4]);
  assert.equal(r.text.substring(r.offset(1), r.offset(2)), '🙂');
});
test('pieces join plain cells and keep wide characters and marks apart', () => {
  const r = layout('ab中cdéf', [1, 1, 2, 1, 1, 1, 0, 1]);
  const pieces = plain(r.pieces(80, none));
  assert.deepEqual(pieces, [
    piece(0, 2, 0, 2, 0, 2), piece(2, 3, 2, 3, 2, 2), piece(3, 5, 3, 5, 4, 2),
    piece(5, 7, 5, 7, 6, 1), piece(7, 8, 7, 8, 7, 1),
  ]);
  assert.equal(r.text.substring(pieces[3].from, pieces[3].to), 'é');
});
test('pieces split on style and carry UTF-16 offsets', () => {
  const r = layout('🙂ab🙂c', [2, 1, 1, 2, 1]);
  const units = row.unitRuns([2, 3], 10);
  assert.deepEqual(plain(r.pieces(80, u => u < units.length ? units[u] : -1)), [
    piece(0, 1, 0, 2, 0, 2), piece(1, 2, 2, 3, 2, 1), piece(2, 3, 3, 4, 3, 1),
    piece(3, 4, 4, 6, 4, 2), piece(4, 5, 6, 7, 6, 1),
  ]);
});
test('pieces stop at the last column', () => {
  const r = layout('ab中cd', [1, 1, 2, 1, 1]);
  assert.deepEqual(plain(r.pieces(2, none)), [piece(0, 2, 0, 2, 0, 2)]);
  assert.deepEqual(plain(r.pieces(3, none)).pop(), piece(2, 3, 2, 3, 2, 2));
  assert.deepEqual(plain(r.pieces(5, none)).pop(), piece(3, 4, 3, 4, 4, 1));
});
test('style units past the text are blank cells', () => {
  assert.deepEqual(plain(row.unitRuns([2, 3], 6)), [0, 0, 1, 1, 1]);
  assert.deepEqual(plain(row.unitRuns([2, 3], 3)), [0, 0, 1]);
  assert.deepEqual(plain(row.unitRuns([2, 0, 4], 3)), [0, 0, 2]);
  assert.equal(row.unitRuns([65535, 65535], 2 ** 32).length, 131070, 'the runs size the table, not the grid');
  const r = layout('中', [2]);
  assert.deepEqual([1, 2, 3].map(i => r.column(i)), [2, 3, 4]);
});
test('the cursor counts characters and stays in the grid', () => {
  const r = layout('中áb', [2, 1, 0, 1]);
  const at = (index, cols) => plain(r.cursor(index, cols));
  assert.deepEqual(at(0, 80), { column: 0, cells: 2 });
  assert.deepEqual(at(1, 80), { column: 2, cells: 1 });
  assert.deepEqual(at(3, 80), { column: 3, cells: 1 });
  assert.deepEqual(at(4, 80), { column: 4, cells: 1 });
  assert.deepEqual(at(6, 80), { column: 6, cells: 1 });
  assert.deepEqual(at(40, 10), { column: 9, cells: 1 });
  assert.deepEqual(at(2 ** 32 - 1, 10), { column: 9, cells: 1 });
  const wide = layout('abcdefgh中', [1, 1, 1, 1, 1, 1, 1, 1, 2]);
  assert.deepEqual(plain(wide.cursor(8, 10)), { column: 8, cells: 2 });
  assert.deepEqual(plain(wide.cursor(8, 9)), { column: 7, cells: 2 });
  assert.deepEqual(plain(new row.TerminalRowLayout('', null).cursor(5, 80)), { column: 5, cells: 1 });
  // A cursor past a full row that ends in a wide character covers it.
  assert.deepEqual(plain(layout('ab中', [1, 1, 2]).cursor(3, 4)), { column: 2, cells: 2 });
});
console.log(`1..${count}`);
