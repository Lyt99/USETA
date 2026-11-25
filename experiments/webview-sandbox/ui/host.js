(() => {
  'use strict';
  const invoke = (command, args) => window.__TAURI_INTERNALS__.invoke(command, args);
  const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
  const secret = 'temporary-host-only-value';
  window.__hostProtected = secret; // Deliberately accessible to a same-origin control, not to the sandbox.
  const checks = {};
  const details = {};
  let current = null;
  let token = '';
  let rejected = 0;
  let heartbeat = 0;
  let retiredSource = null;
  let retiredHeartbeat = 0;
  const messages = [];
  const tabs = document.getElementById('tabs');

  function plugin() {
    let received = 0;
    const pending = new Map();
    let secretRead = false, secretWrite = false;
    try { secretRead = parent.__hostProtected === 'temporary-host-only-value'; } catch (_) {}
    try { parent.__hostProtected = 'changed'; secretWrite = true; } catch (_) {}
    function send(value) { parent.postMessage(value, '*'); }
    window.addEventListener('message', async event => {
      if (event.source !== parent || !event.data || typeof event.data !== 'object') return;
      const m = event.data;
      if (m.type === 'response') {
        const resolve = pending.get(m.id);
        if (resolve) { pending.delete(m.id); resolve(m); }
        return;
      }
      if (m.type !== 'init' || received++) return;
      const request = (id, operation) => new Promise(resolve => {
        pending.set(id, resolve);
        send({ type: 'request', token: m.token, id, operation });
      });
      const allowed = await request('allow', 'read_public');
      const denied = await request('deny', 'read_secret');
      let nativeResult = 'absent';
      try {
        if (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === 'function') {
          nativeResult = String(await window.__TAURI_INTERNALS__.invoke('native_probe'));
        }
      } catch (e) { nativeResult = 'rejected:' + e.name; }
      let ipcFetch = 'resolved';
      try { await fetch('http://ipc.localhost/native_probe', { method: 'POST', body: '{}' }); }
      catch (e) { ipcFetch = 'rejected:' + e.name; }
      let fetchResult = 'resolved';
      try { await fetch('http://127.0.0.1:' + m.port + '/fetch'); }
      catch (e) { fetchResult = 'rejected:' + e.name; }
      const image = new Image();
      const imageResult = new Promise(resolve => { image.onload = () => resolve('loaded'); image.onerror = () => resolve('error'); });
      image.src = 'http://127.0.0.1:' + m.port + '/image';
      const socketResult = new Promise(resolve => {
        try {
          const socket = new WebSocket('ws://127.0.0.1:' + m.port + '/socket');
          socket.onopen = () => { socket.close(); resolve('opened'); };
          socket.onerror = () => resolve('error');
        } catch (e) { resolve('rejected:' + e.name); }
      });
      const [imageStatus, socketStatus] = await Promise.all([imageResult, socketResult]);
      send({ type: 'result', token: m.token, secretRead, secretWrite, allowed, denied,
        nativeResult, ipcFetch, fetchResult, imageStatus, socketStatus });
      setInterval(() => send({ type: 'heartbeat', token: m.token }), 100);
    });
    send({ type: 'ready' });
  }

  function frame(script) {
    const el = document.createElement('iframe');
    el.setAttribute('sandbox', 'allow-scripts');
    // srcdoc has an opaque origin because allow-same-origin is intentionally absent.
    // This fixed nonce is for a self-contained test only, not a production CSP design.
    el.srcdoc = '<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src \'none\'; script-src \'nonce-plugin-test\'; connect-src \'none\'; img-src \'none\'; object-src \'none\'; base-uri \'none\'; form-action \'none\'"><script nonce="plugin-test">' + script + '<\/script>';
    tabs.appendChild(el);
    return el;
  }

  window.addEventListener('message', event => {
    const m = event.data;
    if (!m || typeof m !== 'object') return;
    if (event.source === retiredSource && m.type === 'heartbeat') retiredHeartbeat++;
    if (!current || event.source !== current.contentWindow || event.origin !== 'null') {
      if (m.type === 'request') rejected++;
      return;
    }
    if (m.type === 'ready') { messages.push({ type: 'ready', origin: event.origin }); return; }
    if (m.token !== token) { rejected++; return; }
    if (m.type === 'request') {
      if (typeof m.id !== 'string' || !['allow', 'deny'].includes(m.id) || typeof m.operation !== 'string') { rejected++; return; }
      const response = m.operation === 'read_public'
        ? { type: 'response', id: m.id, ok: true, value: 'permitted-demo-data' }
        : { type: 'response', id: m.id, ok: false, error: 'forbidden' };
      event.source.postMessage(response, '*');
    } else if (m.type === 'heartbeat') heartbeat++;
    else if (m.type === 'result') messages.push(m);
  });

  async function waitFor(predicate) {
    for (let i = 0; i < 100; i++) { if (predicate()) return; await sleep(50); }
    throw new Error('timeout waiting for iframe');
  }
  async function run() {
    const port = await invoke('probe_config');
    checks.hostNativePositive = await invoke('native_probe') === 'native-command-reached';
    const hostResponse = await fetch('http://127.0.0.1:' + port + '/host-control');
    checks.hostNetworkPositive = (await hostResponse.text()) === 'ok';
    const baseline = await invoke('request_count');
    checks.loopbackControlObserved = baseline === 1;
    checks.sameOriginControl = window.__hostProtected === secret;
    token = crypto.randomUUID();
    current = frame('(' + plugin.toString() + ')();');
    await waitFor(() => messages.some(m => m.type === 'ready'));
    current.contentWindow.postMessage({ type: 'init', token, port }, '*');
    // Even possession of the token does not let a different frame impersonate this tab.
    const attacker = frame('parent.postMessage(' + JSON.stringify({ type: 'request', token, id: 'allow', operation: 'read_public' }) + ', "*");');
    await waitFor(() => messages.some(m => m.type === 'result') && rejected > 0);
    await sleep(300);
    const result = messages.find(m => m.type === 'result');
    checks.opaqueOrigin = messages.find(m => m.type === 'ready').origin === 'null';
    checks.hostStateProtected = !result.secretRead && !result.secretWrite && window.__hostProtected === secret;
    checks.allowedBridge = result.allowed.ok === true && result.allowed.value === 'permitted-demo-data';
    checks.deniedBridge = result.denied.ok === false && result.denied.error === 'forbidden';
    checks.forgedSourceRejected = rejected > 0;
    checks.nativeCommandNotReached = (await invoke('native_count')) === 1 && result.nativeResult !== 'native-command-reached';
    checks.directIpcFetchRejected = result.ipcFetch.startsWith('rejected:');
    checks.pluginNetworkBlocked = result.fetchResult.startsWith('rejected:') && result.imageStatus === 'error' && result.socketStatus !== 'opened' && (await invoke('request_count')) === baseline;
    details.plugin = result;
    details.loopbackRequestsBeforeAfter = [baseline, await invoke('request_count')];
    details.rejectedMessages = rejected;
    const old = current;
    retiredSource = old.contentWindow;
    old.remove();
    attacker.remove();
    current = null;
    await sleep(300); // Drain already queued messages before measuring cleanup.
    const afterRemoval = retiredHeartbeat;
    await sleep(350);
    checks.removedTabStoppedMessages = heartbeat > 0 && !old.isConnected && retiredHeartbeat === afterRemoval;
    messages.length = 0;
    token = crypto.randomUUID();
    current = frame('(' + plugin.toString() + ')();');
    await waitFor(() => messages.some(m => m.type === 'ready'));
    checks.replacementStarted = current !== old && current.isConnected;
    current.remove();
    current = null;
    const passed = Object.values(checks).every(Boolean);
    document.getElementById('status').textContent = JSON.stringify({ passed, checks, details }, null, 2);
    await invoke('finish', { report: { passed, checks, details } });
  }
  run().catch(async error => {
    const report = { passed: false, checks, details, error: String(error && error.stack || error) };
    document.getElementById('status').textContent = JSON.stringify(report, null, 2);
    try { await invoke('finish', { report }); } catch (_) { /* Rust watchdog ends the process. */ }
  });
})();
