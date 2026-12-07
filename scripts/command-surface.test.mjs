import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const read = (path) => readFileSync(join(ROOT, path), 'utf8');
const parse = (path) => JSON.parse(read(path));

// The only command names the Tauri shell is allowed to expose. Everything else
// is served through the authenticated loopback management API.
const EXPECTED_COMMANDS = [
  'management_bootstrap',
  'open_notification_settings',
  'open_logs_directory',
  'pick_project_folder',
  'open_project_page',
  'get_lid_protection',
  'set_lid_protection',
  'open_main_window',
  'hide_tray_window',
  'quit_app',
  'get_autostart',
  'set_autostart',
];

// Non-command permissions capabilities may grant (event listeners + native mac titlebar).
const ALLOWED_PLATFORM_PERMISSIONS = [
  'core:event:allow-listen',
  'core:event:allow-unlisten',
  'core:window:allow-start-dragging',
  'core:window:allow-internal-toggle-maximize',
];

// Windows a capability may target.
const ALLOWED_WINDOWS = ['main', 'tray', 'island'];

// Exact contract for capabilities defined inline in tauri.conf.json (never in a file).
const INLINE_CAPABILITIES = {
  'main-macos-drag': {
    windows: ['main'],
    permissions: ['core:window:allow-start-dragging', 'core:window:allow-internal-toggle-maximize'],
  },
};

const sort = (values) => [...values].sort();

// Only `allow-<name>` at the start is an app command permission. Scoped plugin
// permissions (`core:*:allow-*`) are platform permissions, not commands.
const commandOf = (permission) => {
  const match = /^allow-([a-z][a-z0-9-]*)$/.exec(permission);
  return match ? match[1].replace(/-/g, '_') : null;
};

function handlerNames() {
  const match = read('src-tauri/src/lib.rs').match(/generate_handler!\s*\[([\s\S]*?)\]/);
  assert.ok(match, 'generate_handler! macro not found in lib.rs');
  return (
    match[1]
      .split(',')
      .map((entry) => entry.trim())
      .filter(Boolean)
      // Commands live in different modules (`tray::`, `commands::app::`, the crate
      // root). The ACL contract is the bare command name, so compare the leaf.
      .map((entry) => entry.split('::').pop())
  );
}

function manifestNames() {
  const match = read('src-tauri/build.rs').match(/\.commands\s*\(\s*&\s*\[([\s\S]*?)\]\s*\)/);
  assert.ok(match, 'AppManifest::commands not found in build.rs');
  return [...match[1].matchAll(/"([a-z][a-z0-9_]*)"/g)].map((found) => found[1]);
}

function fileCapabilities() {
  const dir = join(ROOT, 'src-tauri/capabilities');
  const files = readdirSync(dir).filter((name) => name.endsWith('.json'));
  assert.ok(files.length > 0, 'no capability files found');
  return files.map((file) => ({
    source: `capabilities/${file}`,
    cap: parse(`src-tauri/capabilities/${file}`),
  }));
}

function inlineAndRefEntries() {
  const caps = parse('src-tauri/tauri.conf.json').app?.security?.capabilities;
  assert.ok(Array.isArray(caps), 'app.security.capabilities not found in tauri.conf.json');
  return {
    inline: caps
      .filter((entry) => entry && typeof entry === 'object')
      .map((cap) => ({ source: `tauri.conf.json:${cap.identifier}`, cap })),
    refs: caps.filter((entry) => typeof entry === 'string'),
  };
}

function assertExact(label, actual, expected) {
  assert.equal(actual.length, expected.length, `${label}: expected ${expected.length} entries, got ${actual.length}`);
  assert.equal(new Set(actual).size, actual.length, `${label}: duplicate entries`);
  assert.deepEqual(sort(actual), sort(expected), `${label}: differs from the 12-command contract`);
}

test('generate_handler! exposes exactly the 12 bootstrap/platform commands', () => {
  assertExact('generate_handler!', handlerNames(), EXPECTED_COMMANDS);
});

test('AppManifest::commands exposes exactly the 12 bootstrap/platform commands', () => {
  assertExact('AppManifest::commands', manifestNames(), EXPECTED_COMMANDS);
});

test('generate_handler! and AppManifest::commands are identical sets', () => {
  assert.deepEqual(sort(handlerNames()), sort(manifestNames()), 'handler and manifest registrations diverged');
});

test('every capability is local-only, targets allowed windows, and has no remote entry', () => {
  const all = [...fileCapabilities(), ...inlineAndRefEntries().inline];
  assert.ok(all.length > 0, 'no capabilities found');
  for (const { source, cap } of all) {
    assert.equal(cap.local, true, `${source}: only local capabilities are allowed (local: true)`);
    assert.ok(!('remote' in cap), `${source}: remote capability entries are forbidden`);
    assert.ok(Array.isArray(cap.windows), `${source}: windows must be an array`);
    for (const window of cap.windows) {
      assert.ok(ALLOWED_WINDOWS.includes(window), `${source}: window "${window}" is not in the allowlist`);
    }
  }
});

test('referenced file capability identifiers all resolve', () => {
  const fileIds = fileCapabilities().map(({ cap }) => cap.identifier);
  const refs = inlineAndRefEntries().refs;
  for (const ref of refs) {
    assert.ok(fileIds.includes(ref), `tauri.conf.json references unknown capability file "${ref}"`);
  }
});

test('inline capabilities match their exact window/permission contract with no business command or remote', () => {
  const inline = inlineAndRefEntries().inline;
  const seen = new Set();
  for (const { source, cap } of inline) {
    const contract = INLINE_CAPABILITIES[cap.identifier];
    assert.ok(contract, `${source}: unexpected inline capability "${cap.identifier}"`);
    assert.ok(!seen.has(cap.identifier), `${source}: duplicate inline capability`);
    seen.add(cap.identifier);

    assert.deepEqual(sort(cap.windows), sort(contract.windows), `${source}: windows differ from the contract`);
    assert.deepEqual(
      sort(cap.permissions),
      sort(contract.permissions),
      `${source}: platform permissions differ from the contract`,
    );
    for (const permission of cap.permissions) {
      assert.equal(commandOf(permission), null, `${source}: business command "${permission}" forbidden inline`);
      assert.ok(!permission.includes('remote'), `${source}: remote permission "${permission}" forbidden inline`);
    }
  }
  assert.deepEqual(
    sort([...seen]),
    sort(Object.keys(INLINE_CAPABILITIES)),
    'inline capability set changed (missing or unexpected definition)',
  );
});

test('capabilities grant only the 12 command permissions plus the allowed platform permissions', () => {
  const permissions = [...fileCapabilities(), ...inlineAndRefEntries().inline].flatMap(({ cap }) => cap.permissions);
  const commandPermissions = permissions.map(commandOf).filter(Boolean);
  assertExact('capability command permissions', commandPermissions, EXPECTED_COMMANDS);

  const platformPermissions = permissions.filter((permission) => commandOf(permission) === null);
  const unexpected = sort(platformPermissions).filter(
    (permission) => !ALLOWED_PLATFORM_PERMISSIONS.includes(permission),
  );
  assert.deepEqual(unexpected, [], `capabilities grant unexpected platform permissions: ${unexpected.join(', ')}`);
});

// acl-manifests.json is a TRACKED schema (not a build-generated ignored file), so it is
// present right after `npm ci`, before any `cargo build`. Read it statically; never skip.
test('tracked ACL manifest schema exposes only the 12 app commands in allow and deny', () => {
  const acl = parse('src-tauri/gen/schemas/acl-manifests.json')['__app-acl__'];
  assert.ok(acl?.permissions && typeof acl.permissions === 'object', '__app-acl__.permissions missing');
  const entries = Object.values(acl.permissions);
  assert.ok(entries.length > 0, '__app-acl__.permissions is empty');

  const allow = new Set();
  const deny = new Set();
  for (const entry of entries) {
    for (const command of entry.commands?.allow ?? []) allow.add(command);
    for (const command of entry.commands?.deny ?? []) deny.add(command);
  }
  assertExact('ACL allow commands', [...allow], EXPECTED_COMMANDS);
  assertExact('ACL deny commands', [...deny], EXPECTED_COMMANDS);

  const expectedIdentifiers = [
    ...EXPECTED_COMMANDS.map((name) => `allow-${name.replace(/_/g, '-')}`),
    ...EXPECTED_COMMANDS.map((name) => `deny-${name.replace(/_/g, '-')}`),
  ];
  assert.deepEqual(
    sort(Object.keys(acl.permissions)),
    sort(expectedIdentifiers),
    'generated ACL permission set changed',
  );
});
