const assert = require('node:assert/strict');
const vm = require('node:vm');

// A deliberately naive embedding exposes one host-created API function.
// The test only reads the current process ID; it reads no real secrets or files.
const hostApi = () => 'ok';
const result = vm.runInNewContext(
  'hostApi.constructor("return process")().pid',
  { hostApi },
  { timeout: 100 },
);
assert.equal(result, process.pid);
console.log('PASS: an exposed host function let the VM reach the enclosing Node process');
console.log('RESULT: node:vm contexts are not a security boundary');
